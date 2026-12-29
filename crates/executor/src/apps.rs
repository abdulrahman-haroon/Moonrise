use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};

use crate::win::{self, Outcome};

pub struct App {
    pub name: String,
    id: String,
}

fn text(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: GetDisplayName returns a NUL-terminated string that we free exactly once.
    unsafe {
        let raw = item.GetDisplayName(kind).ok()?;
        let value = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast()));
        value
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
            apps.push(App { name, id });
        }
    }
    Ok(apps)
}

impl App {
    pub fn launch(&self) -> Outcome<()> {
        win::shell_open(&format!("shell:AppsFolder\\{}", self.id))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_installed_apps() {
        let _com = uiautomation::UIAutomation::new().unwrap();
        let apps = super::installed().unwrap();
        assert!(apps.len() > 5);
        assert!(apps.iter().all(|a| !a.name.is_empty()));
    }
}
