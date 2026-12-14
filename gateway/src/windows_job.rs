use std::{
    io,
    marker::PhantomData,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};

use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, SetLastError},
    System::{
        JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, OpenJobObjectW,
            QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
        },
        Threading::{
            DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
            LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            UpdateProcThreadAttribute,
        },
    },
};

const JOB_OBJECT_QUERY: u32 = 4;

pub struct ConsoleJob(OwnedHandle);

impl ConsoleJob {
    pub fn create(id: &str) -> io::Result<Self> {
        let name = job_name(id)?;
        // Reset the thread-local value so only this call can report a collision.
        let (handle, error) = unsafe {
            SetLastError(0);
            let handle = CreateJobObjectW(null(), name.as_ptr());
            (handle, GetLastError())
        };
        if handle.is_null() {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        if error == ERROR_ALREADY_EXISTS {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub fn attributes(&self, pty: Option<isize>) -> io::Result<JobAttributes<'_>> {
        let count = if pty.is_some() { 2 } else { 1 };
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(std::mem::size_of::<usize>())];
        let attributes = storage.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(attributes, count, 0, &mut bytes) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let list = JobAttributes {
            storage,
            job_handle: Box::new([self.0.as_raw_handle()]),
            _job: PhantomData,
        };
        if unsafe {
            UpdateProcThreadAttribute(
                attributes,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                list.job_handle.as_ptr().cast(),
                std::mem::size_of::<HANDLE>(),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if let Some(handle) = pty
            && unsafe {
                UpdateProcThreadAttribute(
                    attributes,
                    0,
                    windows_sys::Win32::System::Threading::PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
                        as usize,
                    handle as *const std::ffi::c_void,
                    std::mem::size_of::<isize>(),
                    null_mut(),
                    null(),
                )
            } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(list)
    }

    pub fn empty(&self) -> io::Result<bool> {
        let mut status = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        if unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut status as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(status.ActiveProcesses == 0)
    }

    pub fn terminate(&self) -> io::Result<()> {
        if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub struct JobAttributes<'job> {
    storage: Vec<usize>,
    job_handle: Box<[HANDLE; 1]>,
    _job: PhantomData<&'job ConsoleJob>,
}

impl JobAttributes<'_> {
    pub fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for JobAttributes<'_> {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

// Use only for an identity durably reserved before CreateProcessW. A controller
// restart does not prove anything about filesystem, Git, or external effects.
pub fn known_empty(id: &str) -> bool {
    let Ok(name) = job_name(id) else {
        return false;
    };
    let handle = unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, name.as_ptr()) };
    if handle.is_null() {
        return unsafe { GetLastError() } == ERROR_FILE_NOT_FOUND;
    }
    ConsoleJob(unsafe { OwnedHandle::from_raw_handle(handle) })
        .empty()
        .unwrap_or(false)
}

fn job_name(id: &str) -> io::Result<Vec<u16>> {
    let identity =
        uuid::Uuid::parse_str(id).map_err(|_| io::Error::other("invalid console job identity"))?;
    if identity.get_version() != Some(uuid::Version::Random) {
        return Err(io::Error::other("invalid console job identity"));
    }
    Ok(format!("Global\\OMPWorkbenchConsole-{identity}")
        .encode_utf16()
        .chain(Some(0))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_reusing_an_existing_named_job() {
        let identity = uuid::Uuid::new_v4().to_string();
        let job = ConsoleJob::create(&identity).unwrap();
        assert!(job.empty().unwrap());
        assert!(matches!(ConsoleJob::create(&identity), Err(error) if
            error.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32)));
        assert!(known_empty(&identity));
        drop(job);
        assert!(known_empty(&identity));
        assert!(!known_empty("not-a-generated-identity"));
    }
}
