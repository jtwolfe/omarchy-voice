//! Host tool probe. A missing tool is reported. Setup still writes the
//! actions that do not need it, and it does not install packages.

use std::path::Path;

const TOOLS: &[(&str, &str)] = &[
    ("gtk-launch", "required"),
    ("hyprctl", "required"),
    ("xdg-settings", "required"),
    ("playerctl", "recommended"),
];

pub fn probe_lines() -> Vec<String> {
    TOOLS
        .iter()
        .map(|(tool, requirement)| {
            let state = if tool_present(tool) {
                "present"
            } else {
                "missing"
            };
            format!("{tool}: {state} ({requirement})")
        })
        .collect()
}

fn tool_present(name: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| Path::new(&dir).join(name).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playerctl_is_recommended_and_the_others_are_required() {
        let lines = probe_lines();
        assert!(lines
            .iter()
            .any(|line| line.starts_with("playerctl:") && line.contains("recommended")));
        for tool in ["gtk-launch", "hyprctl", "xdg-settings"] {
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&format!("{tool}:")) && line.contains("required")),
                "{tool} missing from {lines:?}"
            );
        }
    }
}
