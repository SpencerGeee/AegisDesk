//! Kill-on-close Job Object: children adopted here (whisper-server) die if AegisDesk crashes.
use std::sync::OnceLock;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

static JOB: OnceLock<isize> = OnceLock::new();

fn job() -> Option<HANDLE> {
    let raw = *JOB.get_or_init(|| unsafe {
        let Ok(h) = CreateJobObjectW(None, None) else { return 0 };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        h.0 as isize // intentionally leaked: closes (and kills members) when our process exits
    });
    (raw != 0).then_some(HANDLE(raw as *mut _))
}

pub fn adopt(pid: u32) {
    let Some(j) = job() else { return };
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) {
            if let Err(e) = AssignProcessToJobObject(j, p) {
                tracing::warn!("job assign failed: {e}");
            }
            let _ = CloseHandle(p);
        }
    }
}
