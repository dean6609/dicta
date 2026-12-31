//! XDG autostart desktop entry management (`$XDG_CONFIG_HOME/autostart/dicta.desktop`).
use std::path::PathBuf;

fn desktop_path() -> Result<PathBuf, String> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .ok_or_else(|| "HOME unavailable".to_string())?;
            PathBuf::from(home).join(".config")
        }
    };
    Ok(base.join("autostart").join("dicta.desktop"))
}

fn format_exec(exec: &str) -> String {
    if exec
        .bytes()
        .any(|b| matches!(b, b' ' | b'\t' | b'"' | b'\\'))
    {
        let mut out = String::with_capacity(exec.len() + 2);
        out.push('"');
        for ch in exec.chars() {
            if matches!(ch, '"' | '\\' | '$' | '`') {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push('"');
        out
    } else {
        exec.to_string()
    }
}

pub fn render_desktop_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Dicta\n\
         Comment=Local voice typing\n\
         Exec={}\n\
         Icon=audio-input-microphone\n\
         Terminal=false\n\
         Categories=Utility;Accessibility;\n\
         X-GNOME-Autostart-enabled=true\n",
        format_exec(exec)
    )
}

pub fn enabled() -> bool {
    desktop_path().ok().is_some_and(|path| path.is_file())
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    let path = desktop_path()?;
    crate::paths::no_link(&path).map_err(|e| e.to_string())?;
    if enable {
        let parent = path
            .parent()
            .ok_or_else(|| "Invalid autostart path".to_string())?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        crate::paths::no_link(parent).map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exec = exe
            .to_str()
            .ok_or_else(|| "Executable path is not valid UTF-8".to_string())?;
        std::fs::write(&path, render_desktop_entry(exec)).map_err(|e| e.to_string())?;
    } else {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_xdg_desktop_entry() {
        let simple = render_desktop_entry("/home/user/.local/bin/dicta");
        assert!(simple.starts_with("[Desktop Entry]\n"));
        assert!(simple.contains("Exec=/home/user/.local/bin/dicta\n"));
        assert!(simple.contains("Terminal=false\n"));
        assert!(simple.contains("X-GNOME-Autostart-enabled=true\n"));

        let spaced = render_desktop_entry("/home/my user/bin/dicta");
        assert!(spaced.contains("Exec=\"/home/my user/bin/dicta\"\n"));
    }
}
