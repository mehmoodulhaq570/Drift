//! The taskbar jump list: "New tab" and "New InPrivate window" tasks. Both start `drift.exe`; a
//! plain start while Drift runs hands over to it and opens a new tab (ADR 0020).

use tracing::{info, warn};
use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_Title,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, StructuredStorage::PROPVARIANT},
        UI::Shell::{
            Common::{IObjectArray, IObjectCollection},
            DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
            PropertiesSystem::IPropertyStore,
            ShellLink,
        },
    },
    core::{HSTRING, Interface, Result},
};

use super::shell::{IN_PRIVATE_ARG, in_background};

/// Sets the tasks for this executable, on a short-lived thread (the shell can be slow).
pub fn install() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    in_background(move || match set_tasks(&exe.to_string_lossy()) {
        Ok(()) => info!("jump list set"),
        Err(e) => warn!(error = %e, "couldn't set the jump list"),
    });
}

fn set_tasks(exe: &str) -> Result<()> {
    // SAFETY: COM is initialized on this thread (in_background); every interface is used only here.
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        let mut max_slots = 0u32;
        // The removed-items array only matters for custom categories, which Drift doesn't have.
        let _removed: IObjectArray = list.BeginList(&mut max_slots)?;
        let tasks: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        tasks.AddObject(&task(exe, "", "New tab", "Open a new tab in Drift")?)?;
        tasks.AddObject(&task(
            exe,
            IN_PRIVATE_ARG,
            "New InPrivate window",
            "Browse without saving history, cookies or cache",
        )?)?;
        list.AddUserTasks(&tasks.cast::<IObjectArray>()?)?;
        list.CommitList()
    }
}

/// A link to `exe args`, shown as `title` with Drift's icon.
fn task(exe: &str, args: &str, title: &str, tip: &str) -> Result<IShellLinkW> {
    // SAFETY: COM is initialized on this thread; the strings outlive each call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        link.SetArguments(&HSTRING::from(args))?;
        link.SetDescription(&HSTRING::from(tip))?;
        link.SetIconLocation(&HSTRING::from(exe), 0)?;
        let store: IPropertyStore = link.cast()?;
        store.SetValue(&PKEY_Title, &PROPVARIANT::from(title))?;
        store.Commit()?;
        Ok(link)
    }
}
