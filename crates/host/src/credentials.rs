use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use rand::RngCore;
use uuid::Uuid;

pub fn load_token(directory: &Path) -> io::Result<String> {
    let path = directory.join("api-token");
    match read_token(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        result => return result,
    }

    let mut bytes = [0; 32];
    rand::rng().fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let temporary = directory.join(format!(".api-token-{}", Uuid::new_v4()));
    let mut file = create_private(&temporary)?;
    let result = (move || {
        file.write_all(token.as_bytes())?;
        file.sync_all()?;
        drop(file);
        Ok(token)
    })();
    let result = result.and_then(|token| match fs::hard_link(&temporary, &path) {
        Ok(()) => Ok(token),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => read_token(&path),
        Err(error) => Err(error),
    });
    let _ = fs::remove_file(temporary);
    result
}

fn read_token(path: &Path) -> io::Result<String> {
    let mut token = String::new();
    File::open(path)?.take(65).read_to_string(&mut token)?;
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid Griddle API token file",
        ));
    }
    Ok(token)
}

#[cfg(unix)]
fn create_private(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
}

#[cfg(windows)]
fn create_private(path: &Path) -> io::Result<File> {
    use std::{
        os::windows::{ffi::OsStrExt, io::FromRawHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            },
            GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    // Allocate aligned storage for TOKEN_USER and the SID returned in the same buffer.
    let mut size = 0;
    let mut process_token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut process_token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    unsafe { GetTokenInformation(process_token, TokenUser, ptr::null_mut(), 0, &mut size) };
    if size == 0 {
        let error = io::Error::last_os_error();
        unsafe { CloseHandle(process_token) };
        return Err(error);
    }
    let mut buffer = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    let read = unsafe {
        GetTokenInformation(
            process_token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    };
    let error = (read == 0).then(io::Error::last_os_error);
    unsafe { CloseHandle(process_token) };
    if let Some(error) = error {
        return Err(error);
    }
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut sid = ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let sid_text = unsafe {
        let length = (0..)
            .find(|&index| *sid.add(index) == 0)
            .expect("terminated SID");
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(sid, length));
        LocalFree(sid.cast());
        text
    };
    // A protected DACL disables inherited ACEs. Only the process user receives access.
    let descriptor_text: Vec<_> = format!("D:P(A;;FA;;;{sid_text})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            descriptor_text.as_ptr(),
            1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &attrs,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    let result = if handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_handle(handle.cast()) })
    };
    unsafe { LocalFree(descriptor) };
    result
}
