use super::*;
use std::sync::mpsc;
use std::time::Duration;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xdongle-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn forwards_pair_requests_and_cleans_up() {
    let dir = temp_dir("control");
    let path = dir.join("sub").join("control");
    let (tx, rx) = mpsc::sync_channel(4);
    let control = Control::start(&path, tx).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o666);

    UnixDatagram::unbound()
        .unwrap()
        .send_to(b"junk", &path)
        .unwrap();
    request_pair(&path).unwrap();
    let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(msg, Msg::Pair));
    assert!(rx.try_recv().is_err());

    control.stop();
    assert!(!path.exists());
    assert!(request_pair(&path).is_err());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn replaces_stale_socket_but_not_live_one() {
    let dir = temp_dir("control-stale");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("control");
    // A socket file nobody listens on any more.
    drop(UnixDatagram::bind(&path).unwrap());
    let (tx, _rx) = mpsc::sync_channel(4);
    let control = Control::start(&path, tx.clone()).unwrap();

    let err = Control::start(&path, tx).err().unwrap();
    assert_eq!(err.kind(), ErrorKind::AddrInUse);

    control.stop();
    fs::remove_dir_all(&dir).unwrap();
}
