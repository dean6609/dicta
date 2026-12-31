//! Handy's vendored GGUF catalog and atomic, verified model downloads.
use crate::engine::{Error, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[derive(Clone, Deserialize)]
pub struct Model {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub description: String,
    pub architecture: String,
    pub license: String,
    pub languages: Vec<String>,
    pub files: Vec<Weights>,
    pub default_quant: String,
    #[serde(default)]
    pub min_engine: String,
    pub capabilities: Capabilities,
    #[serde(default)]
    pub recommended: bool,
}
#[derive(Clone, Deserialize)]
pub struct Capabilities {
    pub lang_detect: bool,
}
#[derive(Clone, Deserialize)]
pub struct Weights {
    pub filename: String,
    pub quant: String,
    pub size_bytes: u64,
    pub sha256: String,
}
#[derive(Deserialize)]
struct Catalog {
    models: Vec<Model>,
}
pub fn catalog() -> &'static [Model] {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    &CATALOG
        .get_or_init(|| {
            serde_json::from_str(include_str!("../models/catalog.json"))
                .expect("validated bundled catalog")
        })
        .models
}
impl Model {
    pub fn language_hint(&self) -> Option<&str> {
        if self.capabilities.lang_detect {
            return None;
        }
        let preferred = crate::locale::text("es", "en");
        self.languages
            .iter()
            .find(|s| s.as_str() == preferred)
            .or_else(|| self.languages.iter().find(|s| s.as_str() == "en"))
            .or_else(|| self.languages.first())
            .map(String::as_str)
    }
    pub fn weights(&self) -> &Weights {
        self.files
            .iter()
            .find(|f| f.quant == self.default_quant)
            .expect("default quantization exists")
    }
    pub fn key(&self) -> String {
        format!("{}/{}", self.id, self.weights().filename)
    }
    pub fn cache_path(&self) -> Result<PathBuf> {
        Ok(crate::paths::data_dir()?.join("models").join(format!(
            "{}-{}",
            &self.weights().sha256[..16],
            self.weights().filename
        )))
    }
    pub fn ready(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == self.weights().size_bytes)
    }
}
pub const GPU_DEFAULT_MODEL_ID: &str = "handy-computer/cohere-transcribe-2.0-gguf";
pub const CPU_DEFAULT_MODEL_ID: &str = "handy-computer/cohere-transcribe-2.0-nano-gguf";
pub const CPU_MAX_MODEL_BYTES: u64 = 1_150 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HardwareInfo {
    pub has_gpu: bool,
    pub vram_bytes: u64,
}

/// Hardware acceleration capabilities probed dynamically without linking
/// `libtranscribe.dll` so `dicta-setup.exe` stays standalone.
pub fn hardware() -> HardwareInfo {
    static HARDWARE: OnceLock<HardwareInfo> = OnceLock::new();
    *HARDWARE.get_or_init(detect_gpu)
}

/// Whether a hardware GPU backend is available on this machine.
pub fn gpu_available() -> bool {
    hardware().has_gpu
}

#[cfg(windows)]
fn detect_gpu() -> HardwareInfo {
    use std::ffi::c_void;
    use std::ptr;
    use windows::core::{s, w};
    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    struct VkInstanceCreateInfo {
        s_type: u32,
        p_next: *const c_void,
        flags: u32,
        p_application_info: *const c_void,
        enabled_layer_count: u32,
        pp_enabled_layer_names: *const *const c_void,
        enabled_extension_count: u32,
        pp_enabled_extension_names: *const *const c_void,
    }

    #[repr(C, align(8))]
    struct VkPhysicalDeviceProperties {
        api_version: u32,
        driver_version: u32,
        vendor_id: u32,
        device_id: u32,
        device_type: u32,
        _padding: [u8; 1024],
    }

    #[repr(C)]
    struct VkMemoryType {
        property_flags: u32,
        heap_index: u32,
    }

    #[repr(C)]
    struct VkMemoryHeap {
        size: u64,
        flags: u32,
        _pad: u32,
    }

    #[repr(C)]
    struct VkPhysicalDeviceMemoryProperties {
        memory_type_count: u32,
        memory_types: [VkMemoryType; 32],
        memory_heap_count: u32,
        memory_heaps: [VkMemoryHeap; 16],
    }

    type VkCreateInstance = unsafe extern "system" fn(
        *const VkInstanceCreateInfo,
        *const c_void,
        *mut *mut c_void,
    ) -> i32;
    type VkEnumeratePhysicalDevices =
        unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32;
    type VkGetPhysicalDeviceProperties =
        unsafe extern "system" fn(*mut c_void, *mut VkPhysicalDeviceProperties);
    type VkGetPhysicalDeviceMemoryProperties =
        unsafe extern "system" fn(*mut c_void, *mut VkPhysicalDeviceMemoryProperties);
    type VkDestroyInstance = unsafe extern "system" fn(*mut c_void, *const c_void);

    struct LoadedLibrary(HMODULE);
    impl Drop for LoadedLibrary {
        fn drop(&mut self) {
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }

    let none = HardwareInfo {
        has_gpu: false,
        vram_bytes: 0,
    };

    // SAFETY: dynamically probing standard Vulkan 1.0 loader entry points;
    // the instance is destroyed before the library is unloaded.
    unsafe {
        let Ok(module) = LoadLibraryW(w!("vulkan-1.dll")) else {
            return none;
        };
        let _guard = LoadedLibrary(module);

        let (Some(p_create), Some(p_enum), Some(p_props), Some(p_destroy)) = (
            GetProcAddress(module, s!("vkCreateInstance")),
            GetProcAddress(module, s!("vkEnumeratePhysicalDevices")),
            GetProcAddress(module, s!("vkGetPhysicalDeviceProperties")),
            GetProcAddress(module, s!("vkDestroyInstance")),
        ) else {
            return none;
        };

        let vk_create: VkCreateInstance = std::mem::transmute(p_create);
        let vk_enum: VkEnumeratePhysicalDevices = std::mem::transmute(p_enum);
        let vk_props: VkGetPhysicalDeviceProperties = std::mem::transmute(p_props);
        let vk_destroy: VkDestroyInstance = std::mem::transmute(p_destroy);
        let vk_mem_props: Option<VkGetPhysicalDeviceMemoryProperties> =
            GetProcAddress(module, s!("vkGetPhysicalDeviceMemoryProperties"))
                .map(|p| std::mem::transmute::<_, VkGetPhysicalDeviceMemoryProperties>(p));

        let info = VkInstanceCreateInfo {
            s_type: 1, // VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO
            p_next: ptr::null(),
            flags: 0,
            p_application_info: ptr::null(),
            enabled_layer_count: 0,
            pp_enabled_layer_names: ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: ptr::null(),
        };
        let mut instance: *mut c_void = ptr::null_mut();
        if vk_create(&info, ptr::null(), &mut instance) != 0 || instance.is_null() {
            return none;
        }

        let mut has_discrete = false;
        let mut discrete_vram: u64 = 0;
        let mut has_integrated = false;
        let mut integrated_vram: u64 = 0;

        let mut count: u32 = 0;
        if vk_enum(instance, &mut count, ptr::null_mut()) == 0 && count > 0 {
            let mut devices = vec![ptr::null_mut(); count as usize];
            let res = vk_enum(instance, &mut count, devices.as_mut_ptr());
            if res == 0 || res == 5 {
                let len = (count as usize).min(devices.len());
                for &dev in &devices[..len] {
                    if dev.is_null() {
                        continue;
                    }
                    let mut props: VkPhysicalDeviceProperties = std::mem::zeroed();
                    vk_props(dev, &mut props);
                    // 1 = VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU
                    // 2 = VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
                    if props.device_type != 1 && props.device_type != 2 {
                        continue;
                    }
                    let mut vram: u64 = 0;
                    if let Some(vk_mem_props) = vk_mem_props {
                        let mut mem: VkPhysicalDeviceMemoryProperties = std::mem::zeroed();
                        vk_mem_props(dev, &mut mem);
                        let heap_count = (mem.memory_heap_count as usize).min(16);
                        for heap in &mem.memory_heaps[..heap_count] {
                            // 1 = VK_MEMORY_HEAP_DEVICE_LOCAL_BIT
                            if (heap.flags & 1) != 0 {
                                vram = vram.saturating_add(heap.size);
                            }
                        }
                    }
                    if props.device_type == 2 {
                        has_discrete = true;
                        discrete_vram = discrete_vram.max(vram);
                    } else {
                        has_integrated = true;
                        integrated_vram = integrated_vram.max(vram);
                    }
                }
            }
        }
        vk_destroy(instance, ptr::null());

        if has_discrete {
            HardwareInfo {
                has_gpu: true,
                vram_bytes: discrete_vram,
            }
        } else if has_integrated {
            HardwareInfo {
                has_gpu: true,
                vram_bytes: integrated_vram,
            }
        } else {
            none
        }
    }
}

#[cfg(target_os = "macos")]
fn detect_gpu() -> HardwareInfo {
    HardwareInfo {
        has_gpu: true,
        vram_bytes: 8 * 1024 * 1024 * 1024,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn detect_gpu() -> HardwareInfo {
    HardwareInfo {
        has_gpu: false,
        vram_bytes: 0,
    }
}

pub fn model_compatible_for(model: &Model, hw: HardwareInfo) -> bool {
    let size = model.weights().size_bytes;
    if !hw.has_gpu {
        size <= CPU_MAX_MODEL_BYTES
    } else if hw.vram_bytes > 0 {
        size <= (hw.vram_bytes.saturating_mul(65) / 100).max(CPU_MAX_MODEL_BYTES)
    } else {
        true
    }
}
pub fn model_compatible(model: &Model) -> bool {
    model_compatible_for(model, hardware())
}
pub fn selected(id: &str) -> &'static Model {
    catalog()
        .iter()
        .find(|m| m.key() == id)
        .unwrap_or_else(recommended)
}
pub fn recommended_for_hw(hw: HardwareInfo) -> &'static Model {
    let gpu_model = catalog()
        .iter()
        .find(|m| m.id == GPU_DEFAULT_MODEL_ID)
        .expect("recommended GPU model in catalog");
    if hw.has_gpu && model_compatible_for(gpu_model, hw) {
        gpu_model
    } else {
        catalog()
            .iter()
            .find(|m| m.id == CPU_DEFAULT_MODEL_ID)
            .expect("recommended CPU model in catalog")
    }
}
pub fn recommended_for(has_gpu: bool) -> &'static Model {
    recommended_for_hw(HardwareInfo {
        has_gpu,
        vram_bytes: if has_gpu { 8 * 1024 * 1024 * 1024 } else { 0 },
    })
}
pub fn recommended() -> &'static Model {
    recommended_for_hw(hardware())
}
pub fn recommendations_for_hw(hw: HardwareInfo) -> Vec<usize> {
    let preferred = crate::locale::text("es", "en");
    let first = catalog()
        .iter()
        .position(|m| m.key() == recommended_for_hw(hw).key())
        .expect("recommended model");
    let mut indices = vec![first];
    let alternatives: Vec<String> =
        serde_json::from_str(include_str!("../models/recommended.json"))
            .expect("validated recommendations");
    for id in &alternatives {
        if let Some(index) = catalog().iter().position(|m| {
            m.id == *id && m.languages.iter().any(|s| s == preferred) && model_compatible_for(m, hw)
        }) {
            if !indices.contains(&index) {
                indices.push(index);
            }
        }
    }
    indices
}
pub fn recommendations_for(has_gpu: bool) -> Vec<usize> {
    recommendations_for_hw(HardwareInfo {
        has_gpu,
        vram_bytes: if has_gpu { 8 * 1024 * 1024 * 1024 } else { 0 },
    })
}
pub fn recommendations() -> Vec<usize> {
    recommendations_for_hw(hardware())
}
pub fn compatible_catalog_for(hw: HardwareInfo) -> Vec<usize> {
    catalog()
        .iter()
        .enumerate()
        .filter_map(|(index, model)| model_compatible_for(model, hw).then_some(index))
        .collect()
}
pub fn compatible_catalog() -> Vec<usize> {
    compatible_catalog_for(hardware())
}
pub fn for_path(path: &Path) -> Result<&'static Model> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::message("Invalid model path"))?;
    catalog()
        .iter()
        .find(|m| name.ends_with(&m.weights().filename))
        .ok_or_else(|| Error::message("Model is not in the supported catalog"))
}
pub fn verify(path: &Path, weights: &Weights) -> Result<()> {
    let mut file = File::open(path).map_err(Error::message)?;
    if file.metadata().map_err(Error::message)?.len() != weights.size_bytes {
        return Err(Error::message("Model size mismatch"));
    }
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(Error::message)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    if format!("{:x}", hash.finalize()) != weights.sha256 {
        return Err(Error::message("Model integrity check failed"));
    }
    Ok(())
}
/// Download the model to its cache path, verifying size and hash. `progress`
/// receives (done, total) and returns false to cancel. A verified cached file
/// or a verified copy from a previous installation is reused without network.
pub fn download(model: &Model, mut progress: impl FnMut(u64, u64) -> bool) -> Result<PathBuf> {
    let weights = model.weights();
    let total = weights.size_bytes;
    let dest = model.cache_path()?;
    crate::paths::no_link(&dest)?;
    if !progress(0, total) {
        return Err(Error::Cancelled);
    }
    if dest.is_file() && verify(&dest, weights).is_ok() {
        return if progress(total, total) {
            Ok(dest)
        } else {
            Err(Error::Cancelled)
        };
    }
    std::fs::create_dir_all(
        dest.parent()
            .ok_or_else(|| Error::message("Invalid model path"))?,
    )
    .map_err(Error::message)?;
    // A unique partial file is never offered to inference. No interrupted download becomes a model.
    let partial = dest.with_extension(format!(
        "{}-{}.part",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(Error::message)?
            .as_nanos()
    ));
    crate::paths::no_link(&partial)?;
    let mut output = File::options()
        .write(true)
        .create_new(true)
        .open(&partial)
        .map_err(Error::message)?;
    let outcome = (|| -> Result<()> {
        let mut hash = Sha256::new();
        let mut done = 0;
        let mut sink = |chunk: &[u8]| -> Result<()> {
            if !progress(done, total) {
                return Err(Error::Cancelled);
            }
            done += chunk.len() as u64;
            if done > total {
                return Err(Error::message("Model download exceeds catalog size"));
            }
            hash.update(chunk);
            output.write_all(chunk).map_err(Error::message)
        };
        if let Some(mut legacy) = legacy_copy(model)? {
            // Reuse a verified model from the previous installation before
            // upgrade removes its owned payload.
            let mut buffer = [0; 64 * 1024];
            loop {
                let count = legacy.read(&mut buffer).map_err(Error::message)?;
                if count == 0 {
                    break;
                }
                sink(&buffer[..count])?;
            }
        } else {
            crate::transfer::get(
                &format!(
                    "/{}/resolve/{}/{}",
                    model.id, model.revision, weights.filename
                ),
                &mut sink,
            )?;
        }
        if done != total || format!("{:x}", hash.finalize()) != weights.sha256 {
            return Err(Error::message("Model integrity check failed"));
        }
        output.sync_all().map_err(Error::message)
    })();
    drop(output);
    if let Err(e) = outcome {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    if let Err(e) = publish(&partial, &dest) {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    Ok(dest)
}

/// A verified model left by an earlier Dictado Lite data cache or bundled installer.
fn legacy_copy(model: &Model) -> Result<Option<File>> {
    let mut candidates = Vec::new();
    if let Ok(legacy_dir) = crate::paths::legacy_data_dir() {
        candidates.push(legacy_dir.join("models").join(format!(
            "{}-{}",
            &model.weights().sha256[..16],
            model.weights().filename
        )));
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Programs/DictadoLite/models")
                .join(&model.weights().filename),
        );
    }
    for legacy in candidates {
        if !model.ready(&legacy) {
            continue;
        }
        if crate::paths::no_link(&legacy).is_err() {
            continue;
        }
        if verify(&legacy, model.weights()).is_err() {
            continue;
        }
        return File::open(&legacy).map(Some).map_err(Error::message);
    }
    Ok(None)
}

/// Atomic replacement; a failed publication leaves the existing model intact.
fn publish(partial: &Path, dest: &Path) -> Result<()> {
    #[cfg(windows)]
    unsafe {
        use std::os::windows::ffi::OsStrExt;
        use windows::{core::PCWSTR, Win32::Storage::FileSystem::*};
        let from: Vec<_> = partial.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<_> = dest.as_os_str().encode_wide().chain(Some(0)).collect();
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .map_err(Error::message)
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(partial, dest).map_err(Error::message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_is_complete_and_pinned() {
        assert_eq!(catalog().len(), 78);
        let version = |text: &str| -> (u32, u32, u32) {
            let parts: Vec<u32> = text
                .split('.')
                .map(|part| part.parse().expect("numeric version component"))
                .collect();
            assert_eq!(parts.len(), 3, "three-part version");
            (parts[0], parts[1], parts[2])
        };
        let engine = version(crate::engine::ENGINE_VERSION);
        let mut keys = std::collections::HashSet::new();
        for model in catalog() {
            assert!(model.id.starts_with("handy-computer/") && !model.id.contains(".."));
            assert_eq!(model.revision.len(), 40);
            assert!(model.revision.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(!model.license.is_empty());
            assert!(!model.languages.is_empty());
            assert!(model
                .files
                .iter()
                .any(|file| file.quant == model.default_quant));
            assert!(version(&model.min_engine) <= engine);
            let mut filenames = std::collections::HashSet::new();
            for weights in &model.files {
                assert!(!weights.filename.is_empty());
                assert!(!weights.filename.contains(['/', '\\', ':']));
                assert!(filenames.insert(weights.filename.as_str()));
                assert!(weights.size_bytes > 0);
                assert_eq!(weights.sha256.len(), 64);
                assert!(weights.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
            }
            assert!(keys.insert(model.key()));
        }
        let cpu = recommended_for(false);
        assert_eq!(cpu.weights().size_bytes, crate::engine::MODEL_BYTES);
        assert_eq!(cpu.weights().sha256, crate::engine::MODEL_SHA256);
        assert_eq!(
            cpu.key(),
            "handy-computer/cohere-transcribe-2.0-nano-gguf/cohere-transcribe-2.0-nano-Q8_0.gguf"
        );
        let gpu = recommended_for(true);
        assert_eq!(gpu.weights().size_bytes, crate::engine::GPU_MODEL_BYTES);
        assert_eq!(gpu.weights().sha256, crate::engine::GPU_MODEL_SHA256);
        assert_eq!(
            gpu.key(),
            "handy-computer/cohere-transcribe-2.0-gguf/cohere-transcribe-2.0-Q8_0.gguf"
        );

        let cpu_recs = recommendations_for(false);
        assert_eq!(cpu_recs.len(), 4);
        assert_eq!(catalog()[cpu_recs[0]].key(), cpu.key());
        let cpu_ids: Vec<&str> = cpu_recs
            .iter()
            .map(|&index| catalog()[index].id.as_str())
            .collect();
        assert_eq!(
            cpu_ids,
            [
                "handy-computer/cohere-transcribe-2.0-nano-gguf",
                "handy-computer/parakeet-ultra-gguf",
                "handy-computer/Qwen3-ASR-0.6B-gguf",
                "handy-computer/whisper-large-v3-turbo-gguf",
            ]
        );
        let cpu_unique: std::collections::HashSet<_> = cpu_recs.iter().collect();
        assert_eq!(cpu_unique.len(), cpu_recs.len());

        let gpu_recs = recommendations_for(true);
        assert_eq!(gpu_recs.len(), 5);
        assert_eq!(catalog()[gpu_recs[0]].key(), gpu.key());
        let gpu_ids: Vec<&str> = gpu_recs
            .iter()
            .map(|&index| catalog()[index].id.as_str())
            .collect();
        assert_eq!(
            gpu_ids,
            [
                "handy-computer/cohere-transcribe-2.0-gguf",
                "handy-computer/cohere-transcribe-2.0-nano-gguf",
                "handy-computer/parakeet-ultra-gguf",
                "handy-computer/Qwen3-ASR-0.6B-gguf",
                "handy-computer/whisper-large-v3-turbo-gguf",
            ]
        );
        let gpu_unique: std::collections::HashSet<_> = gpu_recs.iter().collect();
        assert_eq!(gpu_unique.len(), gpu_recs.len());

        assert_eq!(recommended().key(), recommended_for_hw(hardware()).key());
        assert_eq!(recommendations(), recommendations_for_hw(hardware()));
    }
    #[test]
    fn filters_models_by_hardware_capabilities() {
        const GIB: u64 = 1024 * 1024 * 1024;
        let cohere_2 = catalog()
            .iter()
            .position(|m| m.id == GPU_DEFAULT_MODEL_ID)
            .expect("Cohere Transcribe 2 in catalog");
        let voxtral_24b = catalog()
            .iter()
            .position(|m| m.id == "handy-computer/Voxtral-Small-24B-2507-gguf")
            .expect("Voxtral Small 24B in catalog");

        // 8 GiB GPU: recommends Cohere 2, excludes 16 GiB Voxtral 24B.
        let gpu_8gb = HardwareInfo {
            has_gpu: true,
            vram_bytes: 8 * GIB,
        };
        assert_eq!(recommended_for_hw(gpu_8gb).id, GPU_DEFAULT_MODEL_ID);
        assert!(recommendations_for_hw(gpu_8gb).contains(&cohere_2));
        let compat_8gb = compatible_catalog_for(gpu_8gb);
        assert!(compat_8gb.contains(&cohere_2));
        assert!(!compat_8gb.contains(&voxtral_24b));

        // 2 GiB iGPU: 65% of 2 GiB (~1.3 GiB) cannot fit 2.24 GiB Cohere 2.
        let igpu_2gb = HardwareInfo {
            has_gpu: true,
            vram_bytes: 2 * GIB,
        };
        assert_eq!(recommended_for_hw(igpu_2gb).id, CPU_DEFAULT_MODEL_ID);
        assert!(!recommendations_for_hw(igpu_2gb).contains(&cohere_2));
        let compat_2gb = compatible_catalog_for(igpu_2gb);
        assert!(!compat_2gb.contains(&cohere_2));
        assert!(!compat_2gb.contains(&voxtral_24b));

        // CPU-only: recommends Cohere 2 Nano, excludes Cohere 2 and all >1.15 GiB models.
        let cpu_only = HardwareInfo {
            has_gpu: false,
            vram_bytes: 0,
        };
        assert_eq!(recommended_for_hw(cpu_only).id, CPU_DEFAULT_MODEL_ID);
        assert!(!recommendations_for_hw(cpu_only).contains(&cohere_2));
        let compat_cpu = compatible_catalog_for(cpu_only);
        assert!(!compat_cpu.contains(&cohere_2));
        assert!(!compat_cpu.is_empty());
        for &idx in &compat_cpu {
            assert!(catalog()[idx].weights().size_bytes <= CPU_MAX_MODEL_BYTES);
        }
        for (idx, model) in catalog().iter().enumerate() {
            assert_eq!(
                compat_cpu.contains(&idx),
                model.weights().size_bytes <= CPU_MAX_MODEL_BYTES
            );
        }

        // GPU with unknown (0) VRAM: fallback allows full catalog and recommends Cohere 2.
        let gpu_unknown = HardwareInfo {
            has_gpu: true,
            vram_bytes: 0,
        };
        assert_eq!(recommended_for_hw(gpu_unknown).id, GPU_DEFAULT_MODEL_ID);
        assert_eq!(compatible_catalog_for(gpu_unknown).len(), catalog().len());
    }
    #[test]
    fn rejects_incomplete_and_corrupt_downloads() {
        let path = std::env::temp_dir().join(format!("dicta-download-{}.gguf", std::process::id()));
        let weights = Weights {
            filename: "fixture.gguf".into(),
            quant: "test".into(),
            size_bytes: 3,
            sha256: format!("{:x}", Sha256::digest(b"abc")),
        };
        std::fs::write(&path, b"ab").unwrap();
        assert!(verify(&path, &weights).is_err());
        std::fs::write(&path, b"abd").unwrap();
        assert!(verify(&path, &weights).is_err());
        std::fs::write(&path, b"abc").unwrap();
        assert!(verify(&path, &weights).is_ok());
        std::fs::remove_file(path).unwrap();
    }
}
