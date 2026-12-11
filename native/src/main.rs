//! Fluxmail Desktop on GPUI. The window is drawn here in Rust, and the mail service runs in a Node
//! process that reuses the Electron app's main-process code (`src/sidecar/index.ts`).

mod app;
mod bridge;
mod demo;
mod model;
mod native_events;
mod reader;
mod search;
mod theme;

use std::{
    borrow::Cow,
    fs::{self, File},
    os::fd::AsRawFd as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use gpui::{
    App, AssetSource, Bounds, KeyBinding, Menu, MenuItem, SharedString, TaskExt as _,
    TitlebarOptions, WindowBounds, WindowOptions, actions, point, prelude::*, px, size,
};

use crate::{
    app::{
        Archive, FocusSearch, MailWindow, Refresh, SelectNext, SelectPrevious, ToggleRead,
        ToggleStar, Trash, Undo,
    },
    bridge::{Bridge, SidecarConfig},
};

actions!(fluxmail, [Quit]);

/// The icons in `native/assets/icons`, built into the binary.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "icons/archive.svg" => include_bytes!("../assets/icons/archive.svg"),
            "icons/clock-3.svg" => include_bytes!("../assets/icons/clock-3.svg"),
            "icons/file-text.svg" => include_bytes!("../assets/icons/file-text.svg"),
            "icons/inbox.svg" => include_bytes!("../assets/icons/inbox.svg"),
            "icons/mail.svg" => include_bytes!("../assets/icons/mail.svg"),
            "icons/mail-open.svg" => include_bytes!("../assets/icons/mail-open.svg"),
            "icons/paperclip.svg" => include_bytes!("../assets/icons/paperclip.svg"),
            "icons/refresh-cw.svg" => include_bytes!("../assets/icons/refresh-cw.svg"),
            "icons/search.svg" => include_bytes!("../assets/icons/search.svg"),
            "icons/send.svg" => include_bytes!("../assets/icons/send.svg"),
            "icons/shield-exclamation-point.svg" => {
                include_bytes!("../assets/icons/shield-exclamation-point.svg")
            }
            "icons/star.svg" => include_bytes!("../assets/icons/star.svg"),
            "icons/trash.svg" => include_bytes!("../assets/icons/trash.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Where the Electron app keeps its profile, which this shell shares: the test directory in a
/// debug build, as `AGENTS.md` describes, and Application Support otherwise. A release build
/// ignores the test directory, as a packaged Electron app does.
fn user_data_dir() -> Result<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(directory) = std::env::var_os("FLUXMAIL_DESKTOP_TEST_DATA_DIR")
    {
        return Ok(PathBuf::from(directory));
    }
    let home = std::env::var_os("HOME").context("HOME is not set")?;
    Ok(Path::new(&home).join("Library/Application Support/Fluxmail"))
}

/// Holds the profile, so two copies of Fluxmail never write the same cache. The lock lasts while
/// the returned file stays open here or in the mail service, which inherits it: the service
/// writes the cache, and can still be finishing after this process has ended.
fn lock_profile(directory: &Path) -> Result<File> {
    fs::create_dir_all(directory)?;
    // Take this lock before checking Electron's: Electron checks this one after taking its own
    // (`src/main/native-shell-lock.ts`), so at most one of the two runs.
    let file = File::create(directory.join("fluxmail-native.lock"))?;
    // SAFETY: `file` is open, and flock only reads its descriptor.
    let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if !locked {
        bail!(
            "Another copy of Fluxmail is using the profile in {}.",
            directory.display()
        );
    }
    // SAFETY: `file` is open. Clearing close-on-exec lets the mail service inherit the lock.
    unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) };
    // When both apps start at once, Electron may already hold its lock and be about to quit on
    // seeing this one, so give it a moment rather than leave neither running.
    let deadline = Instant::now() + Duration::from_secs(2);
    while electron_is_running(directory) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    if electron_is_running(directory) {
        bail!(
            "Fluxmail is already open with the profile in {}. Quit it first, or set FLUXMAIL_DESKTOP_TEST_DATA_DIR and FLUXMAIL_DATA_DIR to use another profile.",
            directory.display()
        );
    }
    Ok(file)
}

/// Electron's single-instance lock is a `SingletonLock` link to `<host>-<pid>`.
fn electron_is_running(directory: &Path) -> bool {
    let Ok(target) = fs::read_link(directory.join("SingletonLock")) else {
        return false;
    };
    let Some(pid) = target
        .to_string_lossy()
        .rsplit('-')
        .next()
        .and_then(|pid| pid.parse::<libc::pid_t>().ok())
    else {
        return false;
    };
    // SAFETY: Signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn sidecar_config(user_data_dir: PathBuf) -> SidecarConfig {
    let root = std::env::var_os("FLUXMAIL_NATIVE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    SidecarConfig {
        node: std::env::var_os("FLUXMAIL_NODE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("node")),
        script: root.join(".vite/sidecar/sidecar.cjs"),
        user_data_dir,
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

fn main() -> Result<()> {
    env_logger::init();
    let user_data_dir = user_data_dir()?;
    let _lock = lock_profile(&user_data_dir)?;
    let demo = demo::steps_from_env()?;
    let (bridge, notices) = Bridge::start(sidecar_config(user_data_dir))?;

    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            // Shortcuts that would type into the search field are off while it has focus.
            let list = Some("MailWindow && !SearchInput");
            cx.bind_keys([
                KeyBinding::new("j", SelectNext, list),
                KeyBinding::new("down", SelectNext, list),
                KeyBinding::new("k", SelectPrevious, list),
                KeyBinding::new("up", SelectPrevious, list),
                KeyBinding::new("e", Archive, list),
                KeyBinding::new("#", Trash, list),
                KeyBinding::new("s", ToggleStar, list),
                KeyBinding::new("shift-u", ToggleRead, list),
                KeyBinding::new("z", Undo, list),
                KeyBinding::new("cmd-z", Undo, list),
                KeyBinding::new("/", FocusSearch, list),
                KeyBinding::new("cmd-k", FocusSearch, Some("MailWindow")),
                KeyBinding::new("cmd-r", Refresh, Some("MailWindow")),
                KeyBinding::new("cmd-q", Quit, None),
            ]);
            search::bind_keys(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.set_menus([Menu::new("Fluxmail").items([MenuItem::action("Quit Fluxmail", Quit)])]);

            let shutdown_bridge = bridge.clone();
            cx.on_app_quit(move |_| {
                let bridge = shutdown_bridge.clone();
                async move { bridge.shutdown() }
            })
            .detach();
            cx.on_window_closed(|cx, _| cx.quit()).detach();

            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Fluxmail".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(16.), px(16.))),
                    }),
                    window_min_size: Some(size(px(900.), px(560.))),
                    ..Default::default()
                },
                move |window, cx| cx.new(|cx| MailWindow::new(bridge, notices, demo, window, cx)),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{os::unix::fs::symlink, process::Command};

    use super::*;

    fn profile(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "fluxmail-native-lock-{name}-{}",
            std::process::id()
        ));
        fs::remove_dir_all(&directory).ok();
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    /// Whether `src/main/native-shell-lock.ts` would see the profile as held.
    fn electron_sees_lock(directory: &Path) -> bool {
        let status = Command::new("/usr/bin/lockf")
            .args(["-k", "-s", "-t", "0"])
            .arg(directory.join("fluxmail-native.lock"))
            .arg("/usr/bin/true")
            .status()
            .unwrap();
        status.code() == Some(75)
    }

    #[test]
    fn a_child_process_keeps_the_profile_locked() {
        let directory = profile("child");
        let lock = lock_profile(&directory).unwrap();
        let mut child = Command::new("/bin/sleep").arg("2").spawn().unwrap();
        drop(lock);
        assert!(electron_sees_lock(&directory), "the child holds the lock");
        child.wait().unwrap();
        assert!(
            !electron_sees_lock(&directory),
            "the lock ends with the child"
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn waits_for_an_electron_app_that_is_quitting() {
        let directory = profile("quitting");
        let mut electron = Command::new("/bin/sleep").arg("0.5").spawn().unwrap();
        symlink(
            format!("host-{}", electron.id()),
            directory.join("SingletonLock"),
        )
        .unwrap();
        let reaper = std::thread::spawn(move || electron.wait());
        assert!(lock_profile(&directory).is_ok());
        reaper.join().unwrap().unwrap();
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn refuses_a_running_electron_app() {
        let directory = profile("running");
        let mut electron = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        symlink(
            format!("host-{}", electron.id()),
            directory.join("SingletonLock"),
        )
        .unwrap();
        assert!(lock_profile(&directory).is_err());
        electron.kill().ok();
        electron.wait().ok();
        fs::remove_dir_all(&directory).ok();
    }
}
