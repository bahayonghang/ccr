use zbus::{
    message::{Flags, Header},
    zvariant::{
        Endian,
        serialized::{Context, Data},
    },
};

// 一个扩展字段后紧跟标准的 ReplySerial；解码必须继续且保留已知标志。
fn reply(code: u8, flags: u8) -> [u8; 32] {
    [
        b'l', 2, flags, 1, 0, 0, 0, 0, 1, 0, 0, 0, 16, 0, 0, 0, code, 1, b'u', 0, 11, 0, 0, 0, 5,
        1, b'u', 0, 42, 0, 0, 0,
    ]
}

#[test]
fn extension_fields_and_flags_preserve_the_rest_of_the_header() {
    for code in [10, 42, 255] {
        for flags in [0x02, 0x82, 0xfa] {
            let bytes = reply(code, flags);
            let data = Data::new(&bytes[..], Context::new_dbus(Endian::Little, 0));
            let Ok((header, consumed)) = data.deserialize::<Header<'_>>() else {
                panic!("failed to decode extension field {code}, flags {flags:#x}");
            };
            assert_eq!(consumed, bytes.len());
            assert_eq!(header.reply_serial().map(u32::from), Some(42));
            assert_eq!(header.primary().flags(), Flags::NoAutoStart);
        }
    }
}

#[test]
fn reserved_code_wrong_type_and_truncated_fields_remain_errors() {
    let ctx = Context::new_dbus(Endian::Little, 0);
    // 0 为保留编号；1 是对象路径，不能接受 u32。
    for code in [0, 1] {
        let bytes = reply(code, 0);
        assert!(
            Data::new(&bytes[..], ctx)
                .deserialize::<Header<'_>>()
                .is_err()
        );
    }
    let bytes = reply(42, 0);
    assert!(
        Data::new(&bytes[..22], ctx)
            .deserialize::<Header<'_>>()
            .is_err()
    );
}
