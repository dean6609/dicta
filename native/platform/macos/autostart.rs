//! macOS LaunchAgent autostart (`~/Library/LaunchAgents/com.dicta.app.plist`).
use std::path::PathBuf;

pub const LABEL: &str = "com.dicta.app";

fn plist_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "HOME unavailable".to_string())?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LABEL}.plist")))
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn render_plist(exec: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{LABEL}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{}</string>\n\
         \t\t<string>--daemon</string>\n\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>KeepAlive</key>\n\
         \t<false/>\n\
         \t<key>LimitLoadToSessionType</key>\n\
         \t<string>Aqua</string>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(exec)
    )
}

pub fn enabled() -> bool {
    plist_path().ok().is_some_and(|path| path.is_file())
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    let path = plist_path()?;
    crate::paths::no_link(&path).map_err(|e| e.to_string())?;
    if enable {
        let parent = path
            .parent()
            .ok_or_else(|| "Invalid LaunchAgents path".to_string())?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        crate::paths::no_link(parent).map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exec = exe
            .to_str()
            .ok_or_else(|| "Executable path is not valid UTF-8".to_string())?;
        std::fs::write(&path, render_plist(exec)).map_err(|e| e.to_string())?;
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
    fn renders_valid_launch_agent_plist() {
        let plist = render_plist("/Users/alice/.local/lib/dicta/dicta");
        assert!(plist.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(plist.contains("<string>com.dicta.app</string>"));
        assert!(plist.contains("<string>/Users/alice/.local/lib/dicta/dicta</string>"));
        assert!(plist.contains("<string>--daemon</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(plist.contains("<key>LimitLoadToSessionType</key>\n\t<string>Aqua</string>"));

        let escaped = render_plist("/Users/a & b/<dicta>");
        assert!(escaped.contains("<string>/Users/a &amp; b/&lt;dicta&gt;</string>"));
    }
}
