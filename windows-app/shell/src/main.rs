//! pdfleak as a Windows program: one window, drawn with the WebView2 runtime from files that are
//! built in. The page asks for files by number; it is told their paths, but cannot name one. Only
//! this side opens files, and only those the user dropped, picked in a Windows dialog or opened with the program.
#![windows_subsystem = "windows"]

mod checker;
mod list;

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::{cell::RefCell, ffi::OsString, mem::size_of, path::PathBuf, sync::mpsc};

use webview2_com::{
    CoTaskMemPWSTR, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        Storage::Packaging::Appx::GetCurrentPackageFamilyName,
        System::{
            Com::*, DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Registry::*,
            Threading::CreateMutexW,
        },
        UI::{HiDpi::*, Shell::Common::COMDLG_FILTERSPEC, Shell::*, WindowsAndMessaging::*},
    },
    core::{BOOL, Error, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

const TITLE: PCWSTR = w!("pdfleak");
const CLASS: PCWSTR = w!("PdfleakWindow");
/// ".example" is reserved, so it can never be a real site.
const ORIGIN: &str = "https://pdfleak-app.example/";

const FILES: &[(&str, &str, &[u8])] = &[
    (
        "index.html",
        "text/html; charset=utf-8",
        include_bytes!("../../web/index.html"),
    ),
    (
        "app.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../web/app.js"),
    ),
    (
        "view.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../../web/view.js"),
    ),
    (
        "style.css",
        "text/css; charset=utf-8",
        include_bytes!("../../web/style.css"),
    ),
    (
        "app.css",
        "text/css; charset=utf-8",
        include_bytes!("../../web/app.css"),
    ),
];

/// The only addresses that can be opened, in the user's own browser. All are in index.html.
const LINKS: &[&str] = &[
    "https://github.com/kolesnikovvr/pdfleak",
    "https://github.com/kolesnikovvr/pdfleak#what-it-does-not-see",
    "https://github.com/kolesnikovvr/pdfleak/issues",
    "https://github.com/freelawproject/x-ray",
    "https://www.gnu.org/licenses/agpl-3.0.html",
];

const NEWS: u32 = WM_APP + 1;
const CHOOSE_FILES: u32 = WM_APP + 2;
const CHOOSE_FOLDER: u32 = WM_APP + 3;
const SAVE: u32 = WM_APP + 4;
/// Marks a message from a second start with file names.
const MORE_FILES: usize = 0x7064_666c;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static BUSY: AtomicBool = AtomicBool::new(false);
static RESTARTED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static VIEW: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
}

/// Lets the window fetch the messages for the page. Any thread may call it.
pub fn wake() {
    let window = HWND(WINDOW.load(Ordering::SeqCst) as _);
    if !window.is_invalid() {
        let _ = unsafe { PostMessageW(Some(window), NEWS, WPARAM(0), LPARAM(0)) };
    }
}

fn main() {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    match arguments.first().and_then(|a| a.to_str()) {
        Some(checker::CHECK) => checker::work(false),
        Some(checker::CHECK_EXAMPLE) => checker::work(true),
        _ => {}
    }
    let files = arguments
        .iter()
        .filter_map(|a| std::path::absolute(a).ok())
        .collect();
    if let Err(error) = run(files) {
        say(&format!("pdfleak could not start.\n\n{error}"));
    }
}

fn run(files: Vec<PathBuf>) -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;

        // One window is enough: a second start hands its files to the first.
        let _mutex = CreateMutexW(None, false, w!("Local\\pdfleak.window"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..50 {
                if let Ok(first) = FindWindowW(CLASS, None) {
                    return hand_over(first, &files);
                }
                std::thread::sleep(std::time::Duration::from_millis(100)); // it is still starting, or just closing
            }
        }

        let mut version = PWSTR::null();
        let found = GetAvailableCoreWebView2BrowserVersionString(None, &mut version);
        if found.is_err() || CoTaskMemPWSTR::from(version).to_string().is_empty() {
            say(
                "This program needs the Microsoft Edge WebView2 Runtime, which is part of Windows 11 but is missing here.\n\n\
                 You can get it from Microsoft: developer.microsoft.com/microsoft-edge/webview2/consumer",
            );
            return Ok(());
        }

        let window = create_window()?;
        WINDOW.store(window.0 as isize, Ordering::SeqCst);
        std::thread::spawn(list::work);
        if !files.is_empty() {
            list::add(files);
        }
        create_view(window)?;

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn say(text: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            TITLE,
            MB_OK | MB_ICONINFORMATION,
        )
    };
}

unsafe fn hand_over(first: HWND, files: &[PathBuf]) -> Result<()> {
    unsafe {
        if IsIconic(first).as_bool() {
            let _ = ShowWindow(first, SW_RESTORE);
        }
        let _ = SetForegroundWindow(first);
        let mut names: Vec<u16> = Vec::new();
        for file in files {
            names.extend(file.as_os_str().encode_wide());
            names.push(0);
        }
        if names.is_empty() {
            return Ok(());
        }
        let data = COPYDATASTRUCT {
            dwData: MORE_FILES,
            cbData: (names.len() * 2) as u32,
            lpData: names.as_ptr() as _,
        };
        let mut answer = 0;
        let sent = SendMessageTimeoutW(
            first,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&data as *const _ as isize),
            SMTO_ABORTIFHUNG,
            10_000,
            Some(&mut answer),
        );
        if sent.0 == 0 || answer != 1 {
            say(
                "The open pdfleak window did not take the file, so it was not checked. Please close that window and try again.",
            );
        }
        Ok(())
    }
}

/// The runtime that draws the page needs a folder. Nothing about documents is meant to be in it:
/// the page is private, and crash files are removed at the next start.
fn data_folder() -> PathBuf {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    let mut name = [0u16; 256];
    let mut size = name.len() as u32;
    let packaged =
        unsafe { GetCurrentPackageFamilyName(&mut size, Some(PWSTR(name.as_mut_ptr()))) }
            == ERROR_SUCCESS;
    if packaged {
        let family = String::from_utf16_lossy(&name[..size as usize - 1]);
        local.join("Packages").join(family).join("LocalState")
    } else {
        local.join("pdfleak-app")
    }
}

// ---------- the window ----------

fn dark() -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut u32 as *mut _),
            Some(&mut size),
        );
    }
    light == 0
}

/// The background from style.css, so that nothing flashes before the page is drawn.
fn table() -> (u8, u8, u8) {
    if dark() {
        (0x0b, 0x1a, 0x20)
    } else {
        (0xdb, 0xe4, 0xe6)
    }
}

fn dress(window: HWND) {
    let on = BOOL::from(dark());
    let (r, g, b) = table();
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &on as *const _ as *const _,
            size_of::<BOOL>() as u32,
        );
        VIEW.with_borrow(|view| {
            if let Some(view) = view
                .as_ref()
                .and_then(|v| v.cast::<ICoreWebView2Controller2>().ok())
            {
                let _ = view.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                    A: 255,
                    R: r,
                    G: g,
                    B: b,
                });
            }
        });
        let _ = InvalidateRect(Some(window), None, true);
    }
}

fn create_window() -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err(Error::from_thread());
        }
        let style = WS_OVERLAPPEDWINDOW;
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            TITLE,
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            800,
            600,
            None,
            None,
            Some(instance),
            None,
        )?;

        let dpi = GetDpiForWindow(window);
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: scale(1240, dpi),
            bottom: scale(820, dpi),
        };
        AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE(0), dpi)?;
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            &mut screen,
        );
        let work = screen.rcWork;
        let width = (frame.right - frame.left).min(work.right - work.left);
        let height = (frame.bottom - frame.top).min(work.bottom - work.top);
        let x = work.left + (work.right - work.left - width) / 2;
        let y = work.top + (work.bottom - work.top - height) / 2;
        SetWindowPos(
            window,
            None,
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
        dress(window);
        let _ = ShowWindow(window, SW_SHOWDEFAULT);
        Ok(window)
    }
}

fn scale(size: i32, dpi: u32) -> i32 {
    size * dpi as i32 / 96
}

extern "system" fn on_message(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let view = || VIEW.with_borrow(|v| v.clone());
    unsafe {
        match msg {
            WM_SIZE => {
                if let Some(view) = view() {
                    let _ = view.SetIsVisible(wparam.0 as u32 != SIZE_MINIMIZED);
                    fill(window, &view);
                }
            }
            WM_MOVE => {
                if let Some(view) = view() {
                    let _ = view.NotifyParentWindowPositionChanged();
                }
            }
            WM_SETFOCUS => {
                if let Some(view) = view() {
                    let _ = view.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
            }
            WM_GETMINMAXINFO => {
                let dpi = GetDpiForWindow(window);
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: scale(400, dpi),
                    y: scale(480, dpi),
                };
            }
            WM_DPICHANGED => {
                let to = *(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    window,
                    None,
                    to.left,
                    to.top,
                    to.right - to.left,
                    to.bottom - to.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            WM_SETTINGCHANGE => dress(window),
            WM_ERASEBKGND => {
                let (r, g, b) = table();
                let mut area = RECT::default();
                let _ = GetClientRect(window, &mut area);
                let brush = CreateSolidBrush(COLORREF(u32::from_le_bytes([r, g, b, 0])));
                FillRect(HDC(wparam.0 as _), &area, brush);
                let _ = DeleteObject(brush.into());
                return LRESULT(1);
            }
            // The user may have changed a file in another program.
            WM_ACTIVATEAPP if wparam.0 != 0 => list::refresh(None),
            WM_COPYDATA => return LRESULT(take_over(lparam) as isize),
            NEWS => {
                if let Some(page) = view().and_then(|v| v.CoreWebView2().ok()) {
                    for message in list::take_messages() {
                        let _ = page.PostWebMessageAsJson(&HSTRING::from(message));
                    }
                }
            }
            CHOOSE_FILES | CHOOSE_FOLDER | SAVE => {
                // A dialog keeps the window running, so a second one could be asked for.
                if !BUSY.swap(true, Ordering::SeqCst) {
                    let done = match msg {
                        SAVE => save(window, wparam.0 as u64),
                        _ => choose(window, msg == CHOOSE_FOLDER),
                    };
                    if let Err(e) = done
                        && e.code() != ERROR_CANCELLED.to_hresult()
                    {
                        list::notice(&format!("That did not work: {}", e.message()));
                    }
                    BUSY.store(false, Ordering::SeqCst);
                    if let Some(view) = view() {
                        let _ = view.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    }
                }
            }
            WM_DESTROY => {
                WINDOW.store(0, Ordering::SeqCst);
                if let Some(view) = VIEW.take() {
                    let _ = view.Close();
                }
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(window, msg, wparam, lparam),
        }
    }
    LRESULT(0)
}

/// File names from a second start of the program.
unsafe fn take_over(lparam: LPARAM) -> bool {
    // SAFETY: Windows copies the data of WM_COPYDATA into this process.
    let names = unsafe {
        let data = &*(lparam.0 as *const COPYDATASTRUCT);
        if data.dwData != MORE_FILES || data.lpData.is_null() || data.cbData % 2 != 0 {
            return false;
        }
        std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize)
    };
    let names: Vec<u16> = names
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    list::add(
        names
            .split(|c| *c == 0)
            .filter(|n| !n.is_empty())
            .map(|n| OsString::from_wide(n).into())
            .collect(),
    );
    true
}

unsafe fn fill(window: HWND, view: &ICoreWebView2Controller) {
    let mut area = RECT::default();
    unsafe {
        if GetClientRect(window, &mut area).is_ok() {
            let _ = view.SetBounds(area);
        }
    }
}

// ---------- dialogs ----------

fn path_of(item: &IShellItem) -> Result<PathBuf> {
    // SAFETY: a string that ends with 0, copied before it is freed.
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = OsString::from_wide(name.as_wide());
        CoTaskMemFree(Some(name.0 as _));
        Ok(path.into())
    }
}

unsafe fn choose(window: HWND, folder: bool) -> Result<()> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let kind = if folder {
            FOS_PICKFOLDERS
        } else {
            FOS_FILEMUSTEXIST
        };
        dialog.SetOptions(
            dialog.GetOptions()?
                | kind
                | FOS_ALLOWMULTISELECT
                | FOS_FORCEFILESYSTEM
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetTitle(if folder {
            w!("Check all PDFs in a folder")
        } else {
            w!("Choose PDFs to check")
        })?;
        if !folder {
            dialog.SetFileTypes(&[
                COMDLG_FILTERSPEC {
                    pszName: w!("PDF files"),
                    pszSpec: w!("*.pdf"),
                },
                COMDLG_FILTERSPEC {
                    pszName: w!("All files"),
                    pszSpec: w!("*.*"),
                },
            ])?;
        }
        dialog.Show(Some(window))?;
        let chosen = dialog.GetResults()?;
        let mut paths = Vec::new();
        for i in 0..chosen.GetCount()? {
            paths.push(path_of(&chosen.GetItemAt(i)?)?);
        }
        list::add(paths);
        Ok(())
    }
}

unsafe fn save(window: HWND, id: u64) -> Result<()> {
    let Some(name) = list::suggestion(id) else {
        return Ok(());
    };
    let path = unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT | FOS_OVERWRITEPROMPT,
        )?;
        dialog.SetTitle(w!(
            "Save the report. It includes the full paths of the files"
        ))?;
        dialog.SetFileTypes(&[
            COMDLG_FILTERSPEC {
                pszName: w!("Text, for reading"),
                pszSpec: w!("*.txt"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("JSON, for programs"),
                pszSpec: w!("*.json"),
            },
        ])?;
        dialog.SetDefaultExtension(w!("txt"))?;
        dialog.SetFileName(&HSTRING::from(name))?;
        dialog.Show(Some(window))?;
        path_of(&dialog.GetResult()?)?
    };
    let ending = path.extension().unwrap_or_default().to_ascii_lowercase();
    if (ending != "txt" && ending != "json") || list::is_listed(&path) {
        list::notice(
            "The report was not saved. Please choose a name that ends with .txt or .json.",
        );
        return Ok(());
    }
    match std::fs::write(&path, list::report(id, ending == "json")) {
        Ok(()) => list::notice(&format!(
            "Saved as {}.",
            path.file_name().unwrap_or_default().to_string_lossy()
        )),
        Err(e) => list::notice(&format!("The report could not be saved completely: {e}")),
    }
    Ok(())
}

// ---------- the page ----------

/// Runs one of WebView2's "call me when done" functions to its end.
fn wait<T: 'static>(rx: mpsc::Receiver<Option<T>>, done: webview2_com::Result<()>) -> Result<T> {
    done.map_err(|e| match e {
        webview2_com::Error::WindowsError(e) => e,
        other => Error::new(E_FAIL, format!("{other:?}")),
    })?;
    rx.recv()
        .ok()
        .flatten()
        .ok_or_else(|| Error::from(E_POINTER))
}

unsafe fn create_view(window: HWND) -> Result<()> {
    unsafe {
        let folder = data_folder();
        let _ = std::fs::remove_dir_all(folder.join("EBWebView").join("Crashpad").join("reports"));
        let folder = HSTRING::from(folder.as_os_str());
        // A second lock on the page: no host name resolves for it. The built-in files are answered
        // before any name is looked up. (The runtime itself, a part of Windows, can still talk to
        // Microsoft now and then. That cannot be turned off completely from here.)
        let options = CoreWebView2EnvironmentOptions::default();
        options.set_additional_browser_arguments(
            "--disable-background-networking --host-resolver-rules=\"MAP * ~NOTFOUND\"".into(),
        );
        // Crash files could hold document text. With this they are not sent to Microsoft.
        options.set_is_custom_crash_reporting_enabled(true);
        let options: ICoreWebView2EnvironmentOptions = options.into();

        let (tx, rx) = mpsc::channel();
        let done = CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                CreateCoreWebView2EnvironmentWithOptions(None, &folder, &options, &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |code, environment| {
                code?;
                let _ = tx.send(environment);
                Ok(())
            }),
        );
        let environment: ICoreWebView2Environment = wait(rx, done)?;

        let (tx, rx) = mpsc::channel();
        let maker: ICoreWebView2Environment10 = environment.cast()?;
        let private = maker.CreateCoreWebView2ControllerOptions()?;
        private.SetIsInPrivateModeEnabled(true)?;
        let done = CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                maker
                    .CreateCoreWebView2ControllerWithOptions(window, &private, &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |code, controller| {
                code?;
                let _ = tx.send(controller);
                Ok(())
            }),
        );
        let controller: ICoreWebView2Controller = wait(rx, done)?;
        if !IsWindow(Some(window)).as_bool() {
            return controller.Close(); // closed while it was loading
        }
        let view = controller.CoreWebView2()?;

        let settings = view.Settings()?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        if let Ok(more) = settings.cast::<ICoreWebView2Settings4>() {
            more.SetIsPasswordAutosaveEnabled(false)?;
            more.SetIsGeneralAutofillEnabled(false)?;
        }
        if let Ok(more) = settings.cast::<ICoreWebView2Settings8>() {
            // Only built-in files are ever shown, so there is no address to look up online.
            more.SetIsReputationCheckingRequired(false)?;
        }

        let mut token = 0;
        view.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let request = args.Request()?;
                let uri = text(|out| request.Uri(out))?;
                args.SetResponse(&answer(&environment, &uri)?)
            })),
            &mut token,
        )?;
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| match args {
                Some(args) => listen(window, &args),
                None => Ok(()),
            })),
            &mut token,
        )?;
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let uri = text(|out| args.Uri(out))?;
                if !uri.starts_with(ORIGIN) {
                    args.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetHandled(true)?;
                let uri = text(|out| args.Uri(out))?;
                if LINKS.contains(&uri.as_str()) {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        &HSTRING::from(uri),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    );
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| match args {
                Some(args) => args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY),
                None => Ok(()),
            })),
            &mut token,
        )?;
        view.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |view, args| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(args) = args {
                    args.ProcessFailedKind(&mut kind)?;
                }
                match kind {
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                        say("The part of Windows that draws this window has stopped. Please start pdfleak again and check your files again.");
                        DestroyWindow(window)?;
                    }
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                        RESTARTED.store(true, Ordering::SeqCst);
                        if let Some(view) = view {
                            view.Reload()?;
                        }
                    }
                    _ => {}
                }
                Ok(())
            })),
            &mut token,
        )?;

        fill(window, &controller);
        controller.SetIsVisible(!IsIconic(window).as_bool())?;
        VIEW.set(Some(controller.clone()));
        dress(window);
        view.Navigate(&HSTRING::from(format!("{ORIGIN}index.html")))?;
        controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
    }
}

/// Everything the page can ask for. It has no way to name a file.
unsafe fn listen(window: HWND, args: &ICoreWebView2WebMessageReceivedEventArgs) -> Result<()> {
    unsafe {
        if !text(|out| args.Source(out))?.starts_with(ORIGIN) {
            return Ok(());
        }
        let message: serde_json::Value =
            serde_json::from_str(&text(|out| args.WebMessageAsJson(out))?).unwrap_or_default();
        let id = message["id"].as_u64().unwrap_or(0);
        let later = |what: u32| PostMessageW(Some(window), what, WPARAM(id as usize), LPARAM(0));
        match message["ask"].as_str().unwrap_or("") {
            "start" => list::greet(RESTARTED.swap(false, Ordering::SeqCst)),
            "files" => later(CHOOSE_FILES)?,
            "folder" => later(CHOOSE_FOLDER)?,
            "save" => later(SAVE)?,
            "result" => {
                list::send_result(id);
                list::refresh(Some(id));
            }
            "again" => list::check_again(id),
            "cancel" => list::cancel(),
            "clear" => list::clear(),
            "example" => list::add_example(),
            "drop" => list::add(dropped(args)?),
            _ => {}
        }
        Ok(())
    }
}

/// The paths of dropped files. They come from the runtime, not from the page: a file made up by
/// the page has none.
unsafe fn dropped(args: &ICoreWebView2WebMessageReceivedEventArgs) -> Result<Vec<PathBuf>> {
    unsafe {
        let objects = args
            .cast::<ICoreWebView2WebMessageReceivedEventArgs2>()?
            .AdditionalObjects()?;
        let mut count = 0;
        objects.Count(&mut count)?;
        let mut paths = Vec::new();
        for i in 0..count {
            let path = objects
                .GetValueAtIndex(i)
                .and_then(|o| o.cast::<ICoreWebView2File>())
                .and_then(|f| text(|out| f.Path(out)));
            match path {
                Ok(path) if !path.is_empty() => paths.push(PathBuf::from(path)),
                _ => {}
            }
        }
        if paths.len() < count as usize || count == 0 {
            list::leave_out(
                "Something you dropped is not a file on this computer and was not checked. Save it to a folder first.",
            );
        }
        Ok(paths)
    }
}

fn text(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut out = PWSTR::null();
    get(&mut out)?;
    Ok(CoTaskMemPWSTR::from(out).to_string())
}

/// Serves a built-in file, and refuses every other address without touching the network.
unsafe fn answer(
    environment: &ICoreWebView2Environment,
    uri: &str,
) -> Result<ICoreWebView2WebResourceResponse> {
    let name = uri
        .strip_prefix(ORIGIN)
        .map(|rest| rest.split(['?', '#']).next().unwrap_or(""));
    unsafe {
        match FILES.iter().find(|(file, ..)| name == Some(file)) {
            Some((_, kind, bytes)) => {
                let headers = format!(
                    "Content-Type: {kind}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff"
                );
                environment.CreateWebResourceResponse(
                    SHCreateMemStream(Some(bytes)).as_ref(),
                    200,
                    w!("OK"),
                    &HSTRING::from(headers),
                )
            }
            None => environment.CreateWebResourceResponse(None, 404, w!("Not Found"), w!("")),
        }
    }
}
