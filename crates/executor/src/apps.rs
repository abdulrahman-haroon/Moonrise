use moonrise_domain::policy::is_blocked_program;
use moonrise_domain::router::plain;
use moonrise_domain::wire::Response;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{GUID, Interface, PWSTR};

use crate::win::{self, Outcome};

const MAX_LIST: usize = 3000;
const MORE: &str = "More apps are installed";
const LINK_TARGET: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};
const LINK_ARGUMENTS: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x436f2667_14e2_4feb_b30a_146c53b5b674),
    pid: 100,
};
const HOSTS: &[&str] = &[
    "cmd",
    "explorer",
    "hh",
    "mmc",
    "msiexec",
    "powershell",
    "python",
    "pythonw",
    "rundll32",
];
const INSTALLERS: &[&str] = &["install", "setup", "unins"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Main,
    System,
    Extra,
}

pub struct App {
    pub name: String,
    id: String,
    item: IShellItem,
}

fn take(raw: windows::core::Result<PWSTR>) -> Option<String> {
    let raw = raw.ok()?;
    // SAFETY: the shell returned this NUL-terminated string to us, and we free it exactly once.
    unsafe {
        let value = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast()));
        value
    }
}

fn text(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: `item` is a live interface, and `take` frees the returned string.
    take(unsafe { item.GetDisplayName(kind) })
}

fn property(item: &IShellItem, key: &PROPERTYKEY) -> String {
    let item = item.cast::<IShellItem2>().ok();
    // SAFETY: `key` outlives the call, and `take` frees the returned string.
    item.and_then(|item| take(unsafe { item.GetString(key) }))
        .unwrap_or_default()
}

fn kind(target: &str, arguments: &str, windows: &str) -> Kind {
    if target.is_empty() || target.starts_with("::") || target.contains('!') {
        return Kind::Main;
    }
    let target = target.to_lowercase();
    let file = target.rsplit(['\\', '/']).next().unwrap_or_default();
    if file.ends_with(".msc") {
        return Kind::System;
    }
    let Some(stem) = file.strip_suffix(".exe") else {
        return Kind::Extra;
    };
    if INSTALLERS.iter().any(|i| stem.starts_with(i))
        || !arguments.trim().is_empty() && HOSTS.contains(&stem)
    {
        Kind::Extra
    } else if target.starts_with(&format!("{}\\", windows.to_lowercase())) {
        Kind::System
    } else {
        Kind::Main
    }
}

pub fn installed() -> Outcome<Vec<App>> {
    // SAFETY: COM is initialised by the caller's thread and every interface is owned.
    let items: IEnumShellItems = unsafe {
        let folder: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).map_err(win::fail)?;
        folder
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(win::fail)?
    };
    let mut apps = Vec::new();
    loop {
        let mut slot = [None];
        let mut fetched = 0;
        // SAFETY: the slice and counter outlive the call.
        let result = unsafe { items.Next(&mut slot, Some(&mut fetched)) };
        let [Some(item)] = slot else { break };
        if result.is_err() || fetched == 0 {
            break;
        }
        if let (Some(name), Some(id)) = (
            text(&item, SIGDN_NORMALDISPLAY),
            text(&item, SIGDN_PARENTRELATIVEPARSING),
        ) && !apps.iter().any(|a: &App| a.name == name)
        {
            apps.push(App { name, id, item });
        }
    }
    Ok(apps)
}

fn names(mut apps: Vec<(String, Kind)>) -> String {
    apps.retain(|(name, kind)| *kind != Kind::Extra && !is_blocked_program(name));
    apps.sort_by_key(|(_, kind)| *kind);
    let short: Vec<String> = apps.iter().map(|(name, _)| plain(name)).collect();
    let mut left = MAX_LIST - MORE.len();
    let mut names: Vec<&str> = Vec::new();
    for ((name, _), short_name) in apps.iter().zip(&short) {
        let shared = short.iter().filter(|s| *s == short_name).count() > 1;
        let shown = if shared { name } else { short_name };
        let length = shown.chars().count() + 1;
        if length > left {
            names.push(MORE);
            break;
        }
        left -= length;
        names.push(shown);
    }
    names.join("\n")
}

pub fn list() -> Outcome<Response> {
    let apps = installed()?
        .into_iter()
        .map(|app| {
            let kind = app.kind();
            (app.name, kind)
        })
        .collect();
    Ok(Response::Found {
        text: names(apps),
        source: "this PC".to_owned(),
        links: Vec::new(),
    })
}

impl App {
    pub fn kind(&self) -> Kind {
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_owned());
        kind(
            &property(&self.item, &LINK_TARGET),
            &property(&self.item, &LINK_ARGUMENTS),
            &windows,
        )
    }

    pub fn launch(&self) -> Outcome<()> {
        win::shell_open(&format!("shell:AppsFolder\\{}", self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, kind: Kind) -> (String, Kind) {
        (name.to_owned(), kind)
    }

    #[test]
    fn the_target_tells_programs_from_documents_and_installers() {
        for (target, arguments, expected) in [
            ("", "", Kind::Main),
            ("::{52205FD8-5DFB-447D-801A-D0B52F2E83E1}", "", Kind::Main),
            ("Vendor.App_abc!Main", "", Kind::Main),
            (r"C:\Office\ONENOTE.EXE", "/memoryWindow start", Kind::Main),
            (r"C:\Python\python.exe", "", Kind::Main),
            (r"C:\Python\python.exe", "-m pydoc -b", Kind::Extra),
            (r"C:\WINDOWS\system32\charmap.exe", "", Kind::System),
            (r"C:\Windows\system32\taskmgr.exe", "/7", Kind::System),
            (r"C:\Windows\system32\cmd.exe", "", Kind::System),
            (r"C:\Windows\system32\cmd.exe", "/k vars.bat", Kind::Extra),
            (r"C:\Windows\SysWOW64\msiexec.exe", "/x {1}", Kind::Extra),
            (r"C:\Windows\system32\eventvwr.msc", "/s", Kind::System),
            (r"C:\App\unins000.exe", "", Kind::Extra),
            (r"C:\App\Doc\index.html", "", Kind::Extra),
            (r"C:\App\readme.txt", "", Kind::Extra),
            ("https://nodejs.org/", "", Kind::Extra),
        ] {
            assert_eq!(kind(target, arguments, r"C:\Windows"), expected, "{target}");
        }
    }

    #[test]
    fn the_list_leaves_out_blocked_programs_and_extras() {
        let apps = vec![
            app("Character Map", Kind::System),
            app("Sticky Notes (Preview)", Kind::Main),
            app("Bitwarden", Kind::Main),
            app("Registry Editor", Kind::System),
            app("Outlook (PWA)", Kind::Main),
            app("Outlook", Kind::Main),
            app("Readme", Kind::Extra),
        ];
        assert_eq!(
            names(apps),
            "Sticky Notes\nOutlook (PWA)\nOutlook\nCharacter Map"
        );
    }

    #[test]
    fn a_long_list_keeps_whole_names_and_drops_system_tools_first() {
        let mut apps = vec![app("Character Map", Kind::System)];
        apps.extend((100..399).map(|i| app(&format!("App {i:05}"), Kind::Main)));
        let text = names(apps);
        assert!(text.chars().count() <= MAX_LIST);
        assert!(
            text.ends_with(MORE) && !text.contains("Character Map"),
            "{text}"
        );
    }

    #[test]
    fn this_pc_list_fits() {
        let _com = uiautomation::UIAutomation::new().unwrap();
        let started = std::time::Instant::now();
        let all = installed().unwrap();
        println!("{} entries in {:?}", all.len(), started.elapsed());
        let Ok(Response::Found { text, .. }) = list() else {
            panic!("no list")
        };
        println!(
            "{} listed, {} characters, {:?}",
            text.lines().count(),
            text.chars().count(),
            started.elapsed()
        );
        assert!(!text.is_empty() && text.chars().count() <= MAX_LIST);
        assert!(!text.contains(['\\', '{', '!']));
        assert!(!text.lines().any(is_blocked_program));
    }

    #[test]
    fn lists_installed_apps() {
        let _com = uiautomation::UIAutomation::new().unwrap();
        let apps = super::installed().unwrap();
        assert!(apps.len() > 5);
        assert!(apps.iter().all(|a| !a.name.is_empty()));
    }
}
