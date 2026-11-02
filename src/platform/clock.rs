use windows::Win32::System::SystemInformation::GetLocalTime;

/// Today's local date as `YYYY-MM-DD`.
pub fn local_date() -> String {
    // SAFETY: GetLocalTime has no preconditions.
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}
