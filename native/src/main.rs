//! Fluxmail Desktop on GPUI. The window is drawn here in Rust, and the mail service runs in a Node
//! process that reuses the Electron app's main-process code (`src/sidecar/index.ts`).

mod app;
mod bridge;
mod demo;
mod editor;
mod model;
mod native_events;
mod pdf_view;
mod reader;
mod search_suggestions;
mod system;
mod termination;
mod text_field;
mod theme;
mod web_view;

use std::{
    borrow::Cow,
    fs::{self, File},
    io::IsTerminal as _,
    os::fd::AsRawFd as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use gpui::{
    App, AssetSource, Bounds, KeyBinding, Menu, MenuItem, OsAction, SharedString, TitlebarOptions,
    WindowBounds, WindowOptions, actions, point, prelude::*, px, size,
};
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};

use crate::{
    app::{
        Archive, CloseMenu, CloseSettings, Compose, FocusSearch, MailWindow, OpenSettings, Refresh,
        SelectNext, SelectPrevious, ToggleRead, ToggleStar, Trash, Undo,
    },
    bridge::{Bridge, SidecarConfig},
    web_view::ns_string,
};

actions!(fluxmail, [Quit]);

/// The icons in `native/assets/icons`, built into the binary.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        macro_rules! icons {
            ($($name:literal),* $(,)?) => {
                match path {
                    $(concat!("icons/", $name, ".svg") => {
                        include_bytes!(concat!("../assets/icons/", $name, ".svg"))
                    })*
                    _ => return Ok(None),
                }
            };
        }
        if path == "brand/icon.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../../build/icon.png"))));
        }
        let bytes: &'static [u8] = icons!(
            "archive",
            "bold",
            "check",
            "chevron-down",
            "chevrons-up-down",
            "clock-3",
            "download",
            "ellipsis",
            "external-link",
            "file-text",
            "forward",
            "image",
            "inbox",
            "italic",
            "link",
            "list",
            "list-ordered",
            "mail",
            "mail-open",
            "minus",
            "monitor",
            "moon",
            "panel-left",
            "paperclip",
            "pencil",
            "redo-2",
            "refresh-cw",
            "reply",
            "reply-all",
            "search",
            "send",
            "settings",
            "shield-exclamation-point",
            "star",
            "star-fill",
            "sun",
            "tag",
            "trash",
            "underline",
            "undo-2",
            "x",
        );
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

/// Whether to keep the window off the screen: with `FLUXMAIL_DESKTOP_E2E_HEADLESS=1`, as the
/// Electron app hides its window and Dock icon for tests, scripted demos and the release
/// verifier's launch check, which runs a release build. The window still draws, and demo clicks
/// reach it. A capture sets the same variable but shows the window on its own virtual display,
/// out of the way.
fn headless() -> bool {
    std::env::var_os("FLUXMAIL_DESKTOP_E2E_HEADLESS").is_some_and(|value| value == "1")
        && std::env::var_os("FLUXMAIL_CAPTURE_DISPLAY_WIDTH").is_none()
}

/// Holds the profile, so two copies of Fluxmail never write the same cache. The lock lasts while
/// the returned file stays open here or in the mail service, which inherits it: the service
/// writes the cache, and can still be finishing after this process has ended.
fn lock_profile(directory: &Path) -> Result<File> {
    fs::create_dir_all(directory)?;
    // Take this lock before checking Electron's. No released Electron version checks this one,
    // so the check below is all that keeps an Electron install off a profile the shell has.
    let file = File::create(directory.join("fluxmail-native.lock"))?;
    // A copy started by Restart waits for the one that started it, and its mail service, to quit.
    let wait = if std::env::var_os(termination::RELAUNCHED).is_some() {
        Duration::from_secs(10)
    } else {
        Duration::ZERO
    };
    let deadline = Instant::now() + wait;
    let locked = loop {
        // SAFETY: `file` is open, and flock only reads its descriptor.
        let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        if locked || Instant::now() >= deadline {
            break locked;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !locked {
        bail!(
            "Another copy of Fluxmail is using the profile in {}.",
            directory.display()
        );
    }
    // SAFETY: `file` is open. Clearing close-on-exec lets the mail service inherit the lock.
    unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) };
    // Electron may be quitting, such as an install that is about to update to this app, so give
    // it a moment before refusing to start.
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

/// Electron's single-instance lock is a `SingletonLock` link to `<host>-<pid>`. A lock left by a
/// crash can name a pid that now belongs to another program, so the process must also be an
/// Electron or Fluxmail executable. The host part isn't compared: the Mac's network name can
/// change while Electron runs.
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
    if pid == std::process::id() as libc::pid_t {
        return false;
    }
    process_path(pid).is_some_and(|path| is_electron(&path))
}

/// Whether an executable is Electron's: the development `Electron` binary, or a packaged app's,
/// which has Electron's framework beside it. The native app's executable is also called
/// `Fluxmail`, so the name alone can't tell them apart.
fn is_electron(executable: &Path) -> bool {
    match executable.file_name().and_then(|name| name.to_str()) {
        Some("Electron") => true,
        Some("Fluxmail") => executable
            .parent()
            .and_then(Path::parent)
            .is_some_and(|contents| {
                contents
                    .join("Frameworks/Electron Framework.framework")
                    .exists()
            }),
        _ => false,
    }
}

/// The executable of a running process, or `None` if there is no such process.
fn process_path(pid: libc::pid_t) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: The buffer is writable for the size passed.
    let length =
        unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 {
        return None;
    }
    buffer.truncate(length as usize);
    Some(PathBuf::from(String::from_utf8_lossy(&buffer).into_owned()))
}

/// The `Contents` folder of the app bundle the shell runs from, if it runs from one.
fn bundle_contents() -> Option<PathBuf> {
    contents_of(&std::env::current_exe().ok()?)
}

/// The `Contents` folder of the app bundle that holds `executable` in `Contents/MacOS`.
fn contents_of(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let in_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && contents.parent()?.extension()? == "app";
    in_bundle.then(|| contents.to_path_buf())
}

/// A bundle carries its own Node and sidecar, which `native/scripts/bundle.sh` copies in. A bare
/// binary runs the repository's sidecar build with the `node` on `PATH`, or the ones that
/// `FLUXMAIL_NATIVE_ROOT` and `FLUXMAIL_NODE` name.
fn sidecar_config(user_data_dir: PathBuf) -> SidecarConfig {
    let (node, script, resources) = match bundle_contents() {
        Some(contents) => (
            contents.join("MacOS/node"),
            contents.join("Resources/sidecar/sidecar.cjs"),
            Some(contents.join("Resources")),
        ),
        None => {
            let root = std::env::var_os("FLUXMAIL_NATIVE_ROOT")
                .map(PathBuf::from)
                .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
            let node = std::env::var_os("FLUXMAIL_NODE")
                .map(PathBuf::from)
                .unwrap_or_else(find_node);
            (node, root.join(".vite/sidecar/sidecar.cjs"), None)
        }
    };
    log::debug!("sidecar: {} {}", node.display(), script.display());
    SidecarConfig {
        node,
        script,
        user_data_dir,
        version: app_version(),
        resources,
    }
}

/// `node` from `PATH`, or from Homebrew's folders when Finder started the app with a short `PATH`.
fn find_node() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|directory| directory.join("node"))
        .find(|node| node.is_file())
        .unwrap_or_else(|| PathBuf::from("node"))
}

/// The desktop app's version from `package.json`, which releases bump, so the shell reports the
/// same version as the Electron app.
fn app_version() -> String {
    serde_json::from_str::<serde_json::Value>(include_str!("../../package.json"))
        .ok()
        .and_then(|package| package["version"].as_str().map(str::to_string))
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// Says why the app quit when it was opened as `Fluxmail.app`, from Finder or `open`,
/// where nobody sees its error output. Scripts that run the binary itself get stderr only.
fn show_startup_error(error: &anyhow::Error) {
    if bundle_contents().is_none()
        || std::io::stderr().is_terminal()
        || std::env::var_os("FLUXMAIL_DESKTOP_E2E_HEADLESS").is_some_and(|value| value == "1")
    {
        return;
    }
    // SAFETY: This runs on the main thread before the app starts, with AppKit loaded by GPUI.
    unsafe {
        let _: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let alert: Retained<AnyObject> = msg_send![class!(NSAlert), new];
        let _: () = msg_send![&*alert, setMessageText: &*ns_string("Fluxmail couldn't start")];
        let _: () = msg_send![&*alert, setInformativeText: &*ns_string(&format!("{error:#}"))];
        let _: isize = msg_send![&*alert, runModal];
    }
}

fn main() -> Result<()> {
    env_logger::init();
    let started = (|| {
        let user_data_dir = user_data_dir()?;
        let lock = lock_profile(&user_data_dir)?;
        let demo = demo::steps_from_env()?;
        let panes = app::Panes::load(&user_data_dir);
        let (bridge, notices) = Bridge::start(sidecar_config(user_data_dir))?;
        anyhow::Ok((lock, demo, panes, bridge, notices))
    })();
    let (lock, demo, panes, bridge, notices) = started.inspect_err(show_startup_error)?;
    termination::keep_out_of_restarts(lock.as_raw_fd());

    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            // Toasts appear and go without moving while Reduce Motion is on, and follow the
            // setting as it changes.
            cx.set_reduce_motion(system::reduce_motion());
            let (motion_changed, mut motion_changes) = futures::channel::mpsc::unbounded();
            system::observe_reduce_motion(move || {
                motion_changed.unbounded_send(()).ok();
            });
            cx.spawn(async move |cx| {
                while futures::StreamExt::next(&mut motion_changes).await.is_some() {
                    cx.update(|cx| cx.set_reduce_motion(system::reduce_motion()));
                }
            })
            .detach();
            // Shortcuts that would type into a text field are off while it has focus, and the
            // mail window's shortcuts are off while Settings or the composer is open.
            let list = Some(
                "MailWindow && !TextInput && !Settings && !Composer && !Onboarding && !AccountSetup && !Preview",
            );
            let mail = Some(
                "MailWindow && !Settings && !Composer && !Onboarding && !AccountSetup && !Preview",
            );
            cx.bind_keys([
                KeyBinding::new("j", SelectNext, list),
                KeyBinding::new("down", SelectNext, list),
                KeyBinding::new("k", SelectPrevious, list),
                KeyBinding::new("up", SelectPrevious, list),
                KeyBinding::new("e", Archive, list),
                KeyBinding::new("#", Trash, list),
                KeyBinding::new("s", ToggleStar, list),
                KeyBinding::new("u", ToggleRead, list),
                KeyBinding::new("z", Undo, list),
                KeyBinding::new("cmd-z", Undo, list),
                KeyBinding::new("/", FocusSearch, list),
                KeyBinding::new("cmd-k", FocusSearch, mail),
                KeyBinding::new("cmd-r", Refresh, mail),
                KeyBinding::new("cmd-f", app::FindInConversation, mail),
                KeyBinding::new("c", Compose, list),
                KeyBinding::new("[", app::ToggleSidebar, list),
                KeyBinding::new("r", app::Reply, list),
                KeyBinding::new("a", app::ReplyAll, list),
                KeyBinding::new("f", app::Forward, list),
                KeyBinding::new(
                    "cmd-,",
                    OpenSettings,
                    Some("MailWindow && !Composer && !Onboarding && !AccountSetup && !Preview"),
                ),
                KeyBinding::new(
                    "cmd-enter",
                    app::SendMessage,
                    Some(app::COMPOSER_KEY_CONTEXT),
                ),
                KeyBinding::new(
                    "escape",
                    app::CloseComposer,
                    Some(app::COMPOSER_KEY_CONTEXT),
                ),
                KeyBinding::new("escape", CloseSettings, Some("Settings")),
                KeyBinding::new(
                    "escape",
                    app::CloseAccountSetup,
                    Some(app::ACCOUNT_SETUP_KEY_CONTEXT),
                ),
                KeyBinding::new("escape", CloseMenu, Some(app::MENU_KEY_CONTEXT)),
                KeyBinding::new("escape", app::ClosePreview, Some(app::PREVIEW_KEY_CONTEXT)),
                KeyBinding::new("cmd-q", Quit, None),
            ]);
            text_field::bind_keys(cx);
            // Without the window to save first, Quit goes through the same check as the Dock's.
            cx.on_action(|_: &Quit, _| termination::terminate());
            // The Edit menu is how AppKit sends Cut, Copy, Paste and Select All to the reading
            // pane and the composer, whose web views take them as `copy:` and the like. GPUI
            // handles the text fields' own shortcuts first, and the menu sends it the rest. The
            // shortcuts shown come from the text field's bindings, so this follows them.
            cx.set_menus([
                Menu::new("Fluxmail").items([
                    MenuItem::action("Settings…", OpenSettings),
                    MenuItem::separator(),
                    MenuItem::action("Quit Fluxmail", Quit),
                ]),
                Menu::new("Edit").items([
                    MenuItem::os_action("Cut", text_field::Cut, OsAction::Cut),
                    MenuItem::os_action("Copy", text_field::Copy, OsAction::Copy),
                    MenuItem::os_action("Paste", text_field::Paste, OsAction::Paste),
                    MenuItem::os_action("Select All", text_field::SelectAll, OsAction::SelectAll),
                ]),
            ]);

            let shutdown_bridge = bridge.clone();
            cx.on_app_quit(move |_| {
                let bridge = shutdown_bridge.clone();
                async move { bridge.shutdown() }
            })
            .detach();
            cx.on_window_closed(|cx, _| termination::leave(cx)).detach();

            let hidden = headless();
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Fluxmail".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(16.), px(16.))),
                    }),
                    window_min_size: Some(size(px(900.), px(560.))),
                    // The window's own titlebar strip moves it, so a press in the search field
                    // selects text instead of moving the window (`app::titlebar_drag`).
                    app_owns_titlebar_drag: true,
                    show: !hidden,
                    focus: !hidden,
                    ..Default::default()
                },
                move |window, cx| cx.new(|cx| MailWindow::new(bridge, notices, demo, panes, window, cx)),
            );
            let executor = cx.foreground_executor().clone();
            cx.spawn(async move |app| {
                let window = match window.await {
                    Ok(window) => window,
                    Err(error) => return log::error!("the window didn't open: {error:#}"),
                };
                let app = app.clone();
                termination::intercept(move || {
                    let mut app = app.clone();
                    executor
                        .spawn(async move {
                            let saving =
                                window.update(&mut app, |this, _, cx| this.quit_after_saving(cx));
                            // Without the window there is nothing left to save.
                            if saving.is_err() {
                                app.update(termination::leave);
                            }
                        })
                        .detach();
                });
            })
            .detach();
            if hidden {
                system::hide_dock_icon();
            } else {
                cx.activate(true);
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{os::unix::fs::symlink, process::Command};

    use super::*;

    #[test]
    fn finds_the_bundle_only_from_its_executable_folder() {
        assert_eq!(
            contents_of(Path::new("/Apps/Fluxmail.app/Contents/MacOS/Fluxmail")),
            Some(PathBuf::from("/Apps/Fluxmail.app/Contents"))
        );
        assert_eq!(
            contents_of(Path::new("/repo/native/target/debug/fluxmail")),
            None
        );
        assert_eq!(
            contents_of(Path::new("/Apps/Folder/Contents/MacOS/fluxmail")),
            None
        );
    }

    fn profile(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "fluxmail-native-lock-{name}-{}",
            std::process::id()
        ));
        fs::remove_dir_all(&directory).ok();
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    /// Whether `lockf`, which a process outside the shell can use to check the lock, sees the
    /// profile as held.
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
    fn tells_a_packaged_electron_app_from_the_native_one() {
        let root =
            std::env::temp_dir().join(format!("fluxmail-is-electron-{}", std::process::id()));
        let electron = root.join("Electron/Fluxmail.app/Contents");
        let native = root.join("Native/Fluxmail.app/Contents");
        fs::create_dir_all(electron.join("Frameworks/Electron Framework.framework")).unwrap();
        fs::create_dir_all(native.join("MacOS")).unwrap();
        assert!(is_electron(&electron.join("MacOS/Fluxmail")));
        assert!(!is_electron(&native.join("MacOS/Fluxmail")));
        assert!(is_electron(Path::new(
            "/repo/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron"
        )));
        assert!(!is_electron(Path::new("/bin/sleep")));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn ignores_a_stale_lock_naming_another_program() {
        let directory = profile("stale");
        let mut other = Command::new("/bin/sleep").arg("5").spawn().unwrap();
        symlink(
            format!("host-{}", other.id()),
            directory.join("SingletonLock"),
        )
        .unwrap();
        let started = Instant::now();
        assert!(lock_profile(&directory).is_ok());
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "no wait for another program"
        );
        other.kill().ok();
        other.wait().ok();
        fs::remove_dir_all(&directory).ok();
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

    /// Starts a copy of `sleep` named like Electron's executable, and points `SingletonLock` at it.
    fn fake_electron(directory: &Path, seconds: &str) -> std::process::Child {
        let executable = directory.join("Electron");
        fs::copy("/bin/sleep", &executable).unwrap();
        // A copied system binary keeps Apple's signature, which no longer matches, so macOS
        // would kill it at launch. An ad hoc signature lets it run.
        let signed = Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(&executable)
            .output()
            .unwrap();
        assert!(signed.status.success(), "codesign failed");
        let electron = Command::new(&executable).arg(seconds).spawn().unwrap();
        symlink(
            format!("host-{}", electron.id()),
            directory.join("SingletonLock"),
        )
        .unwrap();
        electron
    }

    #[test]
    fn waits_for_an_electron_app_that_is_quitting() {
        let directory = profile("quitting");
        let mut electron = fake_electron(&directory, "0.5");
        let reaper = std::thread::spawn(move || electron.wait());
        assert!(lock_profile(&directory).is_ok());
        reaper.join().unwrap().unwrap();
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn refuses_a_running_electron_app() {
        let directory = profile("running");
        let mut electron = fake_electron(&directory, "5");
        assert!(lock_profile(&directory).is_err());
        electron.kill().ok();
        electron.wait().ok();
        fs::remove_dir_all(&directory).ok();
    }
}
