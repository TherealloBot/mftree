//! Explorer's own right-click menu, on its own thread because shell extensions can be slow.
use crate::win::wide;
use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Ole::{OleInitialize, OleUninitialize},
        },
        UI::{
            Shell::{
                CMF_CANRENAME, CMF_EXPLORE, CMF_NORMAL, CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX,
                Common::ITEMIDLIST, IContextMenu, IContextMenu2, IContextMenu3, ILFree, IShellFolder, SHBindToParent,
                SHParseDisplayName,
            },
            WindowsAndMessaging::{
                CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos,
                PostMessageW, RegisterClassW, SW_SHOWNORMAL, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
                TrackPopupMenuEx, WINDOW_EX_STYLE, WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_NULL,
                WNDCLASSW, WS_POPUP,
            },
        },
    },
    core::{Interface, PCSTR, PCWSTR, Result, w},
};

const FIRST: u32 = 1;
const LAST: u32 = 0x7FFF;

thread_local! {
    /// The open menu, which fills in and draws its own submenus through window messages.
    static OPEN: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
}

/// Shows the menu for `path` at the mouse and runs what is chosen. Blocks until it closes, so call it
/// from a thread of its own.
pub fn show(path: &str) -> std::result::Result<(), String> {
    unsafe {
        OleInitialize(None).map_err(|e| e.message())?;
        let result = run(path);
        OPEN.with(|o| o.borrow_mut().take());
        OleUninitialize();
        result.map_err(|e| e.message())
    }
}

struct Pidl(*mut ITEMIDLIST);

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { ILFree(Some(self.0)) };
    }
}

struct Owner(HWND);

impl Drop for Owner {
    fn drop(&mut self) {
        unsafe { _ = DestroyWindow(self.0) };
    }
}

unsafe fn run(path: &str) -> Result<()> {
    unsafe {
        let owner = owner_window()?;
        let mut pidl = Pidl(std::ptr::null_mut());
        SHParseDisplayName(PCWSTR(wide(path).as_ptr()), None, &mut pidl.0, 0, None)?;
        let mut child = std::ptr::null_mut();
        let folder: IShellFolder = SHBindToParent(pidl.0, Some(&mut child))?;
        let items: IContextMenu = folder.GetUIObjectOf(owner.0, &[child as *const ITEMIDLIST], None)?;
        OPEN.with(|o| *o.borrow_mut() = Some(items.clone()));

        let menu = CreatePopupMenu()?;
        // Without CMF_CANRENAME: renaming needs Explorer's own list.
        let flags = (CMF_NORMAL | CMF_EXPLORE) & !CMF_CANRENAME;
        let filled = items.QueryContextMenu(menu, 0, FIRST, LAST, flags).ok();
        let mut at = POINT::default();
        _ = GetCursorPos(&mut at);
        let chosen = if filled.is_ok() {
            // Needed for the menu to close when you click elsewhere.
            _ = SetForegroundWindow(owner.0);
            let c = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, owner.0, None).0 as u32;
            _ = PostMessageW(Some(owner.0), WM_NULL, WPARAM(0), LPARAM(0));
            c
        } else {
            0
        };
        let invoked = if chosen >= FIRST {
            let id = (chosen - FIRST) as usize;
            let info = CMINVOKECOMMANDINFOEX {
                cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                // 0x4000 (UNICODE), 0x100 (NOASYNC): finish on this thread, which is about to end.
                fMask: CMIC_MASK_PTINVOKE | 0x4100,
                hwnd: owner.0,
                lpVerb: PCSTR(id as *const u8),
                lpVerbW: PCWSTR(id as *const u16),
                nShow: SW_SHOWNORMAL.0,
                ptInvoke: at,
                ..Default::default()
            };
            items.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO)
        } else {
            Ok(())
        };
        _ = DestroyMenu(menu);
        filled.and(invoked)
    }
}

/// An invisible window for the menu to belong to.
unsafe fn owner_window() -> Result<Owner> {
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(messages),
            hInstance: instance,
            lpszClassName: w!("mftree-menu"),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly after the first time
        let none: Option<*const CREATESTRUCTW> = None;
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0x80), // tool window: no taskbar button
            w!("mftree-menu"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            none.map(|p| p.cast()),
        )?;
        Ok(Owner(h))
    }
}

unsafe extern "system" fn messages(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        // Clone first: the handler may come back here before it returns.
        let menu = OPEN.with(|o| o.try_borrow().ok().and_then(|m| m.clone()));
        if let Some(menu) = menu {
            let mut out = LRESULT(0);
            if let Ok(m) = menu.cast::<IContextMenu3>() {
                if unsafe { m.HandleMenuMsg2(msg, wp, lp, Some(&mut out)) }.is_ok() {
                    return out;
                }
            } else if let Ok(m) = menu.cast::<IContextMenu2>()
                && unsafe { m.HandleMenuMsg(msg, wp, lp) }.is_ok()
            {
                return LRESULT(0);
            }
        }
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}
