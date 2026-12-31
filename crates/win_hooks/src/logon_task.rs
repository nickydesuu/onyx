//! Opens the bar as soon as the user signs in. Windows opens the programs of
//! its startup list one after another, and the last ones wait for many seconds;
//! a scheduled task does not queue. It needs no administrator rights, since it
//! is only for this user.

use std::path::Path;
use windows::{
    core::{Result, BSTR, PWSTR},
    Win32::{
        Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
            TaskScheduler::{ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN},
            Variant::VARIANT,
        },
    },
};

/// Tells the bar that it was opened this way.
pub const ARGUMENT: &str = "--logon";

/// "PC\user"
fn user() -> Option<String> {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = unsafe { GetUserNameExW(NameSamCompatible, Some(PWSTR(buf.as_mut_ptr())), &mut len) };
    ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// Tasks of all the users share one folder, so each has its own name.
fn name(user: &str) -> String {
    let short: String = user.rsplit('\\').next().unwrap_or(user).chars().filter(|c| c.is_alphanumeric()).collect();
    format!("Onyx {short}")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn definition(user: &str, bar: &Path) -> String {
    let (user, command) = (escape(user), escape(&bar.to_string_lossy()));
    // Priority 4 is the normal one; tasks run below it otherwise.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Opens Onyx when signing in.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{command}</Command><Arguments>{ARGUMENT}</Arguments></Exec></Actions>
</Task>"#
    )
}

fn folder() -> Result<ITaskFolder> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let none = VARIANT::default();
        service.Connect(&none, &none, &none, &none)?;
        service.GetFolder(&BSTR::from("\\"))
    }
}

fn put_in(folder: &ITaskFolder, name: &str, xml: &str) -> Result<()> {
    let none = VARIANT::default();
    let how = TASK_LOGON_INTERACTIVE_TOKEN;
    unsafe {
        folder.RegisterTask(&BSTR::from(name), &BSTR::from(xml), TASK_CREATE_OR_UPDATE.0, &none, &none, how, &none)?;
    }
    Ok(())
}

/// The program that the task opens now, if there is one.
fn opens(folder: &ITaskFolder, name: &str, bar: &Path) -> bool {
    let xml = unsafe { folder.GetTask(&BSTR::from(name)).and_then(|t| t.Xml()) };
    let command = format!("<Command>{}</Command>", escape(&bar.to_string_lossy()));
    xml.is_ok_and(|x| x.to_string().contains(&command))
}

/// Creates it, or points it to where the program is now. Without it the bar
/// still opens, only later.
pub fn put(bar: &Path) -> bool {
    let bar = bar.to_path_buf();
    apart(move || {
        let Some(user) = user() else { return false };
        let Ok(folder) = folder() else { return false };
        opens(&folder, &name(&user), &bar) || put_in(&folder, &name(&user), &definition(&user, &bar)).is_ok()
    })
    .join()
    .unwrap_or(false)
}

/// The same, without waiting for it.
pub fn put_later(bar: &Path) {
    let bar = bar.to_path_buf();
    std::thread::spawn(move || put(&bar));
}

pub fn remove() {
    let done = apart(|| {
        if let (Some(user), Ok(folder)) = (user(), folder()) {
            let _ = unsafe { folder.DeleteTask(&BSTR::from(name(&user)), 0) };
        }
    });
    let _ = done.join();
}

/// On its own thread, to leave alone how the caller uses COM.
fn apart<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> std::thread::JoinHandle<T> {
    std::thread::spawn(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths_are_safe() {
        assert_eq!(name(r"PC\ana.maría"), "Onyx anamaría");
        let xml = definition(r"PC\a&b", Path::new(r"C:\R&D\onyx.exe"));
        assert!(xml.contains(r"<Command>C:\R&amp;D\onyx.exe</Command>") && xml.contains(r"<UserId>PC\a&amp;b</UserId>"));
    }

    /// Creates a task with another name and deletes it: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn windows_accepts_it() {
        let (user, folder) = (user().unwrap(), folder().unwrap());
        let (one, two) = (Path::new(r"C:\R&D\onyx.exe"), Path::new(r"C:\other\onyx.exe"));
        let name = "Onyx test";
        put_in(&folder, name, &definition(&user, one)).unwrap();
        assert!(opens(&folder, name, one) && !opens(&folder, name, two));
        put_in(&folder, name, &definition(&user, two)).unwrap();
        assert!(opens(&folder, name, two));
        unsafe { folder.DeleteTask(&BSTR::from(name), 0) }.unwrap();
        assert!(!opens(&folder, name, two));
    }
}
