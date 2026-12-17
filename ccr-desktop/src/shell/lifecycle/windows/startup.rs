//! Per-user registration with transacted ownership checks.
use super::super::{Startup, Status};
use ::windows::{
    Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, ERROR_UNSUPPORTED_TYPE,
        },
        Storage::FileSystem::{CommitTransaction, CreateTransaction},
        System::Registry::*,
    },
    core::{Owned, PCWSTR, w},
};
use std::{os::windows::ffi::OsStrExt, ptr::null_mut};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: PCWSTR = w!("io.github.ccr.gpui");
pub(crate) struct RunKey;

fn command() -> Option<Vec<u16>> {
    let path = std::env::current_exe().ok()?;
    let command = "\""
        .encode_utf16()
        .chain(path.as_os_str().encode_wide())
        .chain("\" --autostart\0".encode_utf16())
        .collect::<Vec<_>>();
    (command.len() <= 260).then_some(command)
}

fn inspect(key: HKEY, path: PCWSTR, expected: &[u16]) -> Status {
    let mut data = [0_u16; 261];
    let mut bytes = size_of_val(&data) as u32;
    // 严格核对类型、参数、长度和路径，不输出真实路径。
    let result = unsafe {
        RegGetValueW(
            key,
            path,
            VALUE,
            RRF_RT_REG_SZ | RRF_NOEXPAND,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    match result {
        ERROR_FILE_NOT_FOUND => Status::Off,
        ERROR_SUCCESS
            if bytes as usize == size_of_val(expected) && &data[..expected.len()] == expected =>
        {
            Status::On
        }
        ERROR_SUCCESS | ERROR_MORE_DATA | ERROR_UNSUPPORTED_TYPE => Status::Conflict,
        _ => Status::Failed,
    }
}

impl Startup for RunKey {
    fn read(&self) -> Status {
        command().map_or(Status::Failed, |expected| {
            inspect(HKEY_CURRENT_USER, RUN, &expected)
        })
    }

    fn compare_exchange(&self, previous: Status, enable: bool) -> Result<(), Status> {
        let command = command().ok_or(Status::Failed)?;
        // 在同一注册表事务内复核归属并只变更该值。失败时关闭句柄回滚，
        // 不降级为无条件写删，不改变用户的启动应用批准策略。
        unsafe {
            let transaction = Owned::new(
                CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 5000, PCWSTR::null())
                    .map_err(|_| Status::Failed)?,
            );
            let mut key = HKEY::default();
            RegCreateKeyTransactedW(
                HKEY_CURRENT_USER,
                RUN,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                None,
                &mut key,
                None,
                *transaction,
                None,
            )
            .ok()
            .map_err(|_| Status::Failed)?;
            let key = Owned::new(key);
            let current = inspect(*key, PCWSTR::null(), &command);
            if current != previous {
                return Err(current);
            }
            let change = if enable {
                let bytes = command
                    .iter()
                    .flat_map(|c| c.to_le_bytes())
                    .collect::<Vec<_>>();
                RegSetValueExW(*key, VALUE, None, REG_SZ, Some(&bytes))
            } else {
                RegDeleteValueW(*key, VALUE)
            };
            change.ok().map_err(|_| Status::Failed)?;
            CommitTransaction(*transaction).map_err(|_| Status::Failed)
        }
    }
}
