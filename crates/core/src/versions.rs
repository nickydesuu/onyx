//! Programs whose folder has the version in its name. Every update moves them,
//! so what we remember about them must not depend on it.

use std::{fs, path::Path};

/// Stands for the folder of whichever version is installed. Not valid in a
/// file name, so it cannot be a real folder.
const ANY: &str = "app-*";

/// The numbers of a folder such as `app-4.0.1`, which several installers use.
fn version(folder: &str) -> Option<Vec<u64>> {
    let rest = folder.strip_prefix("app-")?;
    let numbers = rest.split(['.', '-', '+']).map_while(|n| n.parse().ok()).collect::<Vec<u64>>();
    (!numbers.is_empty()).then_some(numbers)
}

/// The same path without the version. Other paths stay as they are.
pub fn steady(path: &str) -> String {
    path.split('\\').map(|p| if version(p).is_some() { ANY } else { p }).collect::<Vec<_>>().join("\\")
}

/// The opposite of `steady`: the newest version that has the program.
pub fn current(path: &str) -> String {
    let middle = format!("\\{ANY}\\");
    let Some((root, rest)) = path.split_once(&middle) else { return path.to_string() };
    let folders = fs::read_dir(format!("{root}\\")).into_iter().flatten().flatten();
    folders
        .filter_map(|f| {
            let name = f.file_name().into_string().ok()?;
            let full = format!("{root}\\{name}\\{rest}");
            Some((version(&name)?, full)).filter(|f| Path::new(&f.1).is_file())
        })
        .max()
        .map_or_else(|| path.to_string(), |f| f.1)
}

/// Family of a Store program, from the path of its file: the part of its
/// application id before the `!`, which no update changes.
pub fn store_family(path: &str) -> Option<String> {
    let mut parts = path.split('\\').skip_while(|p| !p.eq_ignore_ascii_case("WindowsApps"));
    // Name_Version_Architecture_Resource_Publisher
    let folder: Vec<&str> = parts.nth(1)?.split('_').collect();
    parts.next()?;
    (folder.len() == 5).then(|| format!("{}_{}", folder[0], folder[4]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_left_out() {
        assert_eq!(steady(r"C:\u\Discord\app-1.0.9180\Discord.exe"), r"C:\u\Discord\app-*\Discord.exe");
        for same in [r"C:\Games\app-store\a.exe", r"C:\a\app\b.exe", "Brave.XYZ", "", r"C:\u\D\app-*\D.exe"] {
            assert_eq!(steady(same), same);
            assert_eq!(current(same), same);
        }
    }

    #[test]
    fn newest_version_is_found() {
        let root = std::env::temp_dir().join(format!("onyx-versions-{}", std::process::id()));
        for (v, has) in [("app-1.9.0", true), ("app-1.10.0", true), ("app-2.0.0", false), ("other", true)] {
            fs::create_dir_all(root.join(v)).unwrap();
            if has {
                fs::write(root.join(v).join("x.exe"), "").unwrap();
            }
        }
        let at = |v: &str| root.join(v).join("x.exe").to_string_lossy().into_owned();
        // Compared as numbers, and only where the program really is.
        assert_eq!(current(&steady(&at("app-1.9.0"))), at("app-1.10.0"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn store_programs_have_a_family() {
        let path = r"C:\Program Files\WindowsApps\Claude_20.10192.1.0_x64__pzs8sxrjxfjjc\app\claude.exe";
        assert_eq!(store_family(path).as_deref(), Some("Claude_pzs8sxrjxfjjc"));
        for other in [r"C:\Users\x\AppData\Local\Microsoft\WindowsApps\wt.exe", r"C:\a\b.exe", "Claude_x!Claude"] {
            assert_eq!(store_family(other), None);
        }
    }
}