use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};

const SHORT: Duration = Duration::from_millis(60);

/// A guard whose paths under `mount` block until the returned sender is dropped.
struct Fake {
    guard: Guard,
    release: Option<Sender<()>>,
    touched: Arc<AtomicUsize>,
    mounts: Arc<Mutex<Vec<PathBuf>>>,
}

fn fake(mount: &Path) -> Fake {
    let (release, rx) = channel::<()>();
    let rx = Mutex::new(rx);
    let touched = Arc::new(AtomicUsize::new(0));
    let (t, m) = (touched.clone(), mount.to_path_buf());
    let touch: Touch = Arc::new(move |p: &Path| {
        if p.starts_with(&m) {
            t.fetch_add(1, Ordering::SeqCst);
            let _ = lock(&rx).recv();
        }
    });
    let mounts = Arc::new(Mutex::new(vec![PathBuf::from("/"), mount.to_path_buf()]));
    let table = mounts.clone();
    let guard = Guard::new(touch, Arc::new(move || lock(&table).clone()), SHORT);
    Fake {
        guard,
        release: Some(release),
        touched,
        mounts,
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn healthy_paths_answer_ready_and_missing_ones_failed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f"), "x").unwrap();
    assert!(is_dir(dir.path()) && is_file(&dir.path().join("f")));
    assert!(
        matches!(metadata(&dir.path().join("none")), Answer::Failed(e) if e.kind() == io::ErrorKind::NotFound)
    );
    let names: Vec<_> = read_dir(dir.path())
        .ready()
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["f"]);
}

#[test]
fn a_hung_mount_is_reported_within_the_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake(dir.path());
    let start = Instant::now();
    assert!(f.guard.metadata(&dir.path().join("a")).is_unresponsive());
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_remembered_mount_answers_at_once_and_no_threads_pile_up() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake(dir.path());
    assert!(f.guard.metadata(dir.path()).is_unresponsive());
    let start = Instant::now();
    for i in 0..200 {
        assert!(
            f.guard
                .metadata(&dir.path().join(format!("x{i}")))
                .is_unresponsive()
        );
    }
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "200 asks took {:?}",
        start.elapsed()
    );
    assert_eq!(f.guard.in_flight(), 1);
    assert_eq!(f.touched.load(Ordering::SeqCst), 1);
}

#[cfg(unix)]
#[test]
fn a_symlink_into_a_hung_mount_does_not_condemn_its_own_directory() {
    let dead = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(dead.path()).unwrap();
    std::os::unix::fs::symlink(&real, home.path().join("nas")).unwrap();
    std::os::unix::fs::symlink(&real, home.path().join("nas2")).unwrap();
    let f = fake(&real);
    assert!(f.guard.metadata(&home.path().join("nas")).is_unresponsive());
    // Another link into the same mount is refused without a second stuck thread.
    assert!(
        f.guard
            .metadata(&home.path().join("nas2"))
            .is_unresponsive()
    );
    assert_eq!(f.touched.load(Ordering::SeqCst), 1);
    assert!(
        f.guard.metadata(home.path()).ready().is_some(),
        "home itself still answers"
    );
}

#[test]
fn a_returning_mount_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = fake(dir.path());
    assert!(f.guard.metadata(dir.path()).is_unresponsive());
    f.release = None; // the stuck thread returns
    wait_until("the mount to be forgotten", || {
        f.guard.metadata(dir.path()).ready().is_some()
    });
    assert_eq!(f.guard.in_flight(), 0);
}

#[test]
fn an_unmounted_mount_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake(dir.path());
    assert!(f.guard.metadata(dir.path()).is_unresponsive());
    lock(&f.mounts).truncate(1);
    // No longer remembered: it is asked again (and, here, hangs again).
    assert!(f.guard.metadata(dir.path()).is_unresponsive());
    assert_eq!(f.touched.load(Ordering::SeqCst), 2);
}

#[test]
fn a_slow_listing_that_makes_progress_is_not_given_up() {
    let dir = tempfile::tempdir().unwrap();
    let guard = Guard::new(Arc::new(|_| {}), Arc::new(Vec::new), SHORT);
    let slow = guard.run(dir.path(), |probe| {
        for _ in 0..8 {
            std::thread::sleep(SHORT / 2);
            probe.tick();
        }
        Ok(1)
    });
    assert_eq!(slow.ready(), Some(1));
}

#[test]
fn mountinfo_mount_points_are_unescaped() {
    let table = "36 35 98:0 /mnt1 /mnt/parent rw - ext3 /dev/root rw\n\
                 37 35 0:5 / /mnt/my\\040nas rw shared:1 - nfs server:/x rw\n";
    assert_eq!(
        parse_mountinfo(table),
        [PathBuf::from("/mnt/parent"), PathBuf::from("/mnt/my nas")]
    );
}
