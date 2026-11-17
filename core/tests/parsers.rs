//! Parser tests driven by fixture files in tests/fixtures/.

use droiddeck_core::adb::proto::split_length_prefixed;
use droiddeck_core::device::*;

fn fixture(name: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn devices_l_fixture() {
    let list = parse_devices_l(&fixture("devices_l.txt"));
    assert_eq!(list.len(), 6);

    let usb = &list[0];
    assert_eq!(usb.serial, "R5CY12ABCDE");
    assert_eq!(usb.state, DeviceState::Device);
    assert_eq!(usb.transport, Transport::Usb);
    assert_eq!(usb.model.as_deref(), Some("SM S938B"));
    assert_eq!(usb.usb.as_deref(), Some("1-1"));

    assert_eq!(list[1].state, DeviceState::Unauthorized);
    assert_eq!(list[1].transport, Transport::Usb);

    assert_eq!(list[2].transport, Transport::Wifi);
    assert_eq!(list[3].transport, Transport::Wifi);
    assert_eq!(list[3].state, DeviceState::Device);

    assert_eq!(list[4].state, DeviceState::NoPermissions);
    assert_eq!(list[4].usb.as_deref(), Some("3-2"));

    assert_eq!(list[5].state, DeviceState::Offline);
}

#[test]
fn track_stream_fixture() {
    let raw = fixture("track_stream_raw.txt");
    // feed byte by byte to make sure partial reads are handled
    let bytes = raw.as_bytes();
    let mut buf = Vec::new();
    let mut msgs = Vec::new();
    for b in bytes {
        buf.push(*b);
        let (m, used) = split_length_prefixed(&buf).unwrap();
        buf.drain(..used);
        msgs.extend(m);
    }
    assert!(buf.is_empty());
    assert_eq!(msgs.len(), 3);
    assert_eq!(parse_devices_l(&msgs[0])[0].state, DeviceState::Unauthorized);
    assert_eq!(parse_devices_l(&msgs[1])[0].state, DeviceState::Device);
    assert!(parse_devices_l(&msgs[2]).is_empty());
}

#[test]
fn getprop_fixture() {
    let m = parse_getprop(&fixture("getprop.txt"));
    let p = props_from_getprop(&m);
    assert_eq!(p.manufacturer, "samsung");
    assert_eq!(p.model, "SM-S938B");
    assert_eq!(p.android_version, "16");
    assert_eq!(p.sdk, "36");
    assert_eq!(p.marketing_name, "Galaxy S25 Ultra");
    assert_eq!(m.get("ro.weird.value").map(String::as_str), Some("has ]: [brackets"));
}

#[test]
fn battery_fixture() {
    let b = parse_dumpsys_battery(&fixture("dumpsys_battery.txt")).unwrap();
    assert_eq!(b.level, 78);
    assert_eq!(b.percent(), 78);
    assert!(b.charging);
    assert_eq!(b.status, "charging");
    assert_eq!(b.plugged, "USB");
    assert!((b.temperature_c - 31.2).abs() < 0.01);
}

#[test]
fn battery_garbage() {
    assert!(parse_dumpsys_battery("nothing here").is_none());
}

#[test]
fn df_and_storage_fixture() {
    let df = parse_df_k(&fixture("df_k.txt"));
    assert_eq!(df["/storage/emulated"].0, 484913104 * 1024);
    assert_eq!(df["/storage/1A2B-3C4D"].1, 123673600 * 1024);
    let sd = parse_storage_ls(&fixture("storage_ls.txt"));
    assert_eq!(sd, vec!["1A2B-3C4D".to_string()]);
}
