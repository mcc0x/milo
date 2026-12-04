//! Identify the per-user Rex Server CLI without searching PATH or running the file.

use std::ffi::{CStr, OsStr, c_char, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::windows::io::AsRawHandle as _;
use std::path::{Component, PathBuf, Prefix};
use std::ptr;

use crate::sys;

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_VER_GET_NEUTRAL: u32 = 2;

#[repr(C)]
#[derive(Default)]
struct TrustFile {
    size: u32,
    path: *const u16,
    file: *mut c_void,
    known_subject: *const c_void,
}

#[repr(C)]
#[derive(Default)]
struct TrustData {
    size: u32,
    policy: *mut c_void,
    sip_client: *mut c_void,
    ui: u32,
    revocation: u32,
    choice: u32,
    file: *mut TrustFile,
    action: u32,
    state: *mut c_void,
    url: *const u16,
    flags: u32,
    context: u32,
    signatures: *mut c_void,
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

#[repr(C)]
struct ProviderCertificate {
    size: u32,
    certificate: *const c_void,
}

#[repr(C)]
struct KeyUsage {
    count: u32,
    identifiers: *const *const c_char,
}

#[link(name = "wintrust")]
unsafe extern "system" {
    fn WinVerifyTrustEx(window: *mut c_void, action: *const Guid, data: *mut TrustData) -> i32;
    fn WTHelperProvDataFromStateData(state: *mut c_void) -> *mut c_void;
    fn WTHelperGetProvSignerFromChain(
        provider: *mut c_void,
        index: u32,
        counter: i32,
        counter_index: u32,
    ) -> *mut c_void;
    fn WTHelperGetProvCertFromChain(signer: *mut c_void, index: u32) -> *const ProviderCertificate;
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CertGetEnhancedKeyUsage(cert: *const c_void, flags: u32, usage: *mut KeyUsage, size: *mut u32) -> i32;
    fn CertGetNameStringW(
        cert: *const c_void,
        kind: u32,
        flags: u32,
        oid: *const c_void,
        name: *mut u16,
        count: u32,
    ) -> u32;
}

#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeExW(flags: u32, path: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoExW(flags: u32, path: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
    fn VerQueryValueW(info: *const c_void, field: *const u16, value: *mut *mut c_void, len: *mut u32) -> i32;
}

pub(super) struct Installed {
    pub path: PathBuf,
    _file: File,
    _folders: Vec<File>,
}

impl Installed {
    pub fn find(excluded: Option<(u64, u64)>) -> io::Result<Self> {
        let local = sys::local_app_data()?;
        let Some(Component::Prefix(prefix)) = local.components().next() else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if !matches!(prefix.kind(), Prefix::Disk(_)) || !local.is_absolute() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut folders = Vec::new();
        let mut path = PathBuf::new();
        for component in local.join(r"Superlogical\Rex\bin").components() {
            path.push(component);
            if !path.is_absolute() {
                continue;
            }
            let folder = OpenOptions::new()
                .access_mode(0x80)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(&path)?;
            let meta = folder.metadata()?;
            if !meta.is_dir()
                || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                || Some(sys::identity(&folder)?) == excluded
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            folders.push(folder);
        }
        path.push("rex-server.exe");
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        if !signed_by_publisher(&wide, &file) || !server_product(&wide) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self { path, _file: file, _folders: folders })
    }
}

fn signed_by_publisher(path: &[u16], file: &File) -> bool {
    let mut info = TrustFile {
        size: u32::try_from(size_of::<TrustFile>()).unwrap(),
        path: path.as_ptr(),
        file: file.as_raw_handle(),
        ..Default::default()
    };
    let mut data = TrustData {
        size: u32::try_from(size_of::<TrustData>()).unwrap(),
        ui: 2,     // WTD_UI_NONE
        choice: 1, // WTD_CHOICE_FILE
        file: &raw mut info,
        action: 1,              // WTD_STATEACTION_VERIFY
        flags: 0x1000 | 0x2000, // cache only; refuse MD2/MD4
        ..Default::default()
    };
    let action = Guid(0x00AAC56B, 0xCD44, 0x11D0, [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE]);
    // SAFETY: The action, file, NUL-terminated path and both records live until CLOSE below.
    let result = unsafe { WinVerifyTrustEx(ptr::null_mut(), &raw const action, &raw mut data) };
    let valid = result == 0 && publisher(&data);
    data.action = 2; // WTD_STATEACTION_CLOSE
    // SAFETY: Closes the same provider state, including on a failed verification.
    unsafe { WinVerifyTrustEx(ptr::null_mut(), &raw const action, &raw mut data) };
    valid
}

fn publisher(data: &TrustData) -> bool {
    // SAFETY: The provider state is live and has successfully completed signature verification.
    let provider = unsafe { WTHelperProvDataFromStateData(data.state) };
    if provider.is_null() {
        return false;
    }
    // SAFETY: Select the primary signer, not a counter-signing time authority.
    let signer = unsafe { WTHelperGetProvSignerFromChain(provider, 0, 0, 0) };
    if signer.is_null() {
        return false;
    }
    // SAFETY: The certificate is borrowed from the live signer's chain.
    let cert = unsafe { WTHelperGetProvCertFromChain(signer, 0) };
    // SAFETY: A non-null result points to a live CRYPT_PROVIDER_CERT; only its prefix is read.
    let Some(cert) = (unsafe { cert.as_ref() }) else { return false };
    let mut name = [0; 64];
    // SAFETY: The certificate remains live, the OID is NUL-terminated and the output holds 64 UTF-16 units.
    let len = unsafe { CertGetNameStringW(cert.certificate, 3, 0, c"2.5.4.10".as_ptr().cast(), name.as_mut_ptr(), 64) };
    if !name
        .get(..len as usize)
        .is_some_and(|name| name.iter().copied().eq("Superlogical, Inc.".encode_utf16().chain([0])))
    {
        return false;
    }
    let mut buffer = [0usize; 128];
    let mut size = u32::try_from(size_of_val(&buffer)).unwrap();
    let usage = buffer.as_mut_ptr().cast::<KeyUsage>();
    // SAFETY: The aligned buffer holds size bytes and the verified leaf is still live. Read its signed extension only.
    if unsafe { CertGetEnhancedKeyUsage(cert.certificate, 2, usage, &raw mut size) } == 0 {
        return false;
    }
    // SAFETY: A successful call initializes this record and the pointed-to OID list inside the buffer.
    let usage = unsafe { &*usage };
    if usage.count == 0 || usage.identifiers.is_null() {
        return false;
    }
    // SAFETY: The record supplies count initialized, NUL-terminated OID pointers.
    let oids = unsafe { std::slice::from_raw_parts(usage.identifiers, usage.count as usize) };
    oids.iter().any(|oid| {
        // SAFETY: The pointer is borrowed from the live OS-produced list.
        let oid = unsafe { CStr::from_ptr(*oid) };
        oid == c"1.3.6.1.4.1.311.97.209272718.932425684.296390559.765838839"
    })
}

fn server_product(path: &[u16]) -> bool {
    // SAFETY: The path is NUL-terminated. No file is loaded as executable code.
    let size = unsafe { GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, path.as_ptr(), ptr::null_mut()) };
    if !(1..=1024 * 1024).contains(&size) {
        return false;
    }
    let mut info = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: The aligned buffer holds at least size bytes.
    if unsafe { GetFileVersionInfoExW(FILE_VER_GET_NEUTRAL, path.as_ptr(), 0, size, info.as_mut_ptr().cast()) } == 0 {
        return false;
    }
    let query: Vec<u16> = OsStr::new(r"\StringFileInfo\040904b0\ProductName").encode_wide().chain([0]).collect();
    let (mut value, mut length) = (ptr::null_mut(), 0);
    // SAFETY: The version record and query are intact and both outputs are writable.
    if unsafe { VerQueryValueW(info.as_ptr().cast(), query.as_ptr(), &raw mut value, &raw mut length) } == 0
        || value.is_null()
    {
        return false;
    }
    // SAFETY: The buffer owns the returned string of length UTF-16 units, including its terminator.
    let value = unsafe { std::slice::from_raw_parts(value.cast::<u16>(), length as usize) };
    value.iter().copied().eq("Rex Server".encode_utf16().chain([0]))
}
