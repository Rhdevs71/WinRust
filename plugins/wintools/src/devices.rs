//! Devices grouped by class (absent ones too on request), problem codes, enable/disable, rescan, and Windows' own
//! driver update, rollback and removal. Changes need administrator.
use crate::gui::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use winrust_common::{t, tf};

/// Disabling one of these can leave no screen, disk or input to undo it with.
const PROTECTED: [&str; 11] = ["system", "computer", "diskdrive", "display", "keyboard", "mouse", "hidclass", "hdc", "scsiadapter", "volume", "processor"];

#[derive(Clone)]
struct Dev {
    data: SP_DEVINFO_DATA,
    name: String,
    class: String,
    maker: String,
    hwid: String,
    problem: u32,
    absent: bool,
}

thread_local! {
    static DEVS: RefCell<Vec<Dev>> = const { RefCell::new(Vec::new()) };
    static SET: Cell<HDEVINFO> = const { Cell::new(0 as HDEVINFO) };
    static CTL: Cell<[isize; 2]> = const { Cell::new([0; 2]) }; // tree, info
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
}

fn ctl_h(i: usize) -> HWND {
    CTL.get()[i] as HWND
}

fn property(set: HDEVINFO, d: &SP_DEVINFO_DATA, what: u32) -> String {
    let mut b = [0u16; 512];
    let ok = unsafe { SetupDiGetDeviceRegistryPropertyW(set, d, what, null_mut(), b.as_mut_ptr().cast(), 1022, null_mut()) } != 0;
    if ok { from_w(&b) } else { String::new() } // a multi-string gives its first line
}

fn load() {
    if SET.get() != 0 as HDEVINFO {
        unsafe { SetupDiDestroyDeviceInfoList(SET.get()) };
    }
    let present = if HIDDEN.get() { 0 } else { DIGCF_PRESENT };
    let set = unsafe { SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_ALLCLASSES | present) };
    SET.set(set);
    let mut devs = vec![];
    for i in 0.. {
        let mut d: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        d.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set, i, &mut d) } == 0 {
            break;
        }
        let mut name = property(set, &d, SPDRP_FRIENDLYNAME);
        if name.is_empty() {
            name = property(set, &d, SPDRP_DEVICEDESC);
        }
        let (mut status, mut problem) = (0, 0);
        // no status at all = the device is not there now
        let absent = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, d.DevInst, 0) } != 0;
        if absent || status & DN_HAS_PROBLEM == 0 {
            problem = 0;
        }
        devs.push(Dev { data: d, name, class: property(set, &d, SPDRP_CLASS), maker: property(set, &d, SPDRP_MFG), hwid: property(set, &d, SPDRP_HARDWAREID), problem, absent });
    }
    let tree = ctl_h(0);
    send(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, d) in devs.iter().enumerate() {
        let mut b = [0u16; 256];
        let ok = unsafe { SetupDiGetClassDescriptionW(&d.data.ClassGuid, b.as_mut_ptr(), 256, null_mut()) } != 0;
        groups.entry(if ok { from_w(&b) } else { t!("Другие устройства", "Other devices").into() }).or_default().push(i);
    }
    DEVS.set(devs.clone());
    for (class, mut ids) in groups {
        ids.sort_by_key(|&i| devs[i].name.to_lowercase());
        let top = node(tree, 0, &class, -1, true);
        let mut broken = false;
        for i in ids {
            let d = &devs[i];
            broken |= d.problem != 0;
            let label = match (d.absent, d.problem) {
                (true, _) => format!("{} ({})", d.name, t!("отсутствует", "not connected")),
                (false, 0) => d.name.clone(),
                _ => format!("{} ({})", d.name, t!("проблема", "problem", ja: "問題あり", pt: "problema", zh: "有问题", cs: "problém", es: "problema", de: "Problem", fr: "problème", tr: "sorun", tw: "有問題", ko: "문제", id: "bermasalah")),
            };
            node(tree, top, &label, i as isize, false);
        }
        if broken {
            expand(tree, top);
        }
    }
    set_text(ctl_h(1), "");
}

fn selected_dev() -> Option<Dev> {
    let item = tree_next(ctl_h(0), TVGN_CARET, 0);
    let i = tree_param(ctl_h(0), item).filter(|&i| i >= 0)? as usize;
    DEVS.with_borrow(|v| v.get(i).cloned())
}

fn problem_text(code: u32) -> String {
    // the codes a person actually meets, in the words of the original Device Manager
    let text = match code {
        0 => t!("Работает нормально", "Working properly"),
        1 => t!("Устройство настроено неправильно (код 1)", "This device is not configured correctly (code 1)"),
        3 => t!("Драйвер повреждён (код 3)", "The driver for this device might be corrupted (code 3)"),
        10 => t!("Устройство не запускается (код 10)", "This device cannot start (code 10)"),
        12 => t!("Недостаточно свободных ресурсов (код 12)", "This device cannot find enough free resources (code 12)"),
        14 => t!("Нужна перезагрузка (код 14)", "This device cannot work properly until you restart the computer (code 14)"),
        18 => t!("Переустановите драйверы (код 18)", "Reinstall the drivers for this device (code 18)"),
        19 => t!("Сведения о конфигурации в реестре неполны или повреждены (код 19)", "Configuration information in the registry is incomplete or damaged (code 19)"),
        21 => t!("Устройство удаляется (код 21)", "Windows is removing this device (code 21)"),
        22 => t!("Отключено (код 22)", "Disabled (code 22)"),
        24 => t!("Устройство отсутствует или работает неправильно (код 24)", "This device is not present, not working properly, or does not have all its drivers installed (code 24)"),
        28 => t!("Нет драйвера (код 28)", "The drivers for this device are not installed (code 28)"),
        29 => t!("Отключено прошивкой (код 29)", "This device is disabled because the firmware did not give it the required resources (code 29)"),
        31 => t!("Windows не удаётся загрузить драйверы (код 31)", "This device is not working properly because Windows cannot load the drivers required (code 31)"),
        32 => t!("Служба драйвера отключена (код 32)", "A driver (service) for this device has been disabled (code 32)"),
        37 => t!("Windows не удаётся инициализировать драйвер (код 37)", "Windows cannot initialize the device driver (code 37)"),
        38 => t!("Предыдущий экземпляр драйвера ещё в памяти (код 38)", "Windows cannot load the device driver because a previous instance is still in memory (code 38)"),
        39 => t!("Драйвер повреждён или отсутствует (код 39)", "Windows cannot load the device driver; it may be corrupted or missing (code 39)"),
        41 => t!("Драйвер загружен, но устройство не найдено (код 41)", "Windows loaded the driver but cannot find the hardware device (code 41)"),
        43 => t!("Устройство остановлено: оно сообщило о неполадках (код 43)", "Windows has stopped this device because it has reported problems (code 43)"),
        45 => t!("Устройство не подключено (код 45)", "This hardware device is not connected to the computer (code 45)"),
        48 => t!("Драйвер заблокирован (код 48)", "The software for this device has been blocked from starting (code 48)"),
        52 => t!("Не удаётся проверить цифровую подпись драйвера (код 52)", "Windows cannot verify the digital signature for the drivers required (code 52)"),
        c => return tf!("Ошибка, код {c}", "Problem, code {c}"),
    };
    text.into()
}

/// Driver version/date/provider/inf from the device's driver key
/// (`HKLM\SYSTEM\CurrentControlSet\Control\Class\<SPDRP_DRIVER>`), read on selection only.
fn driver_info(d: &Dev) -> Vec<String> {
    let key = property(SET.get(), &d.data, SPDRP_DRIVER);
    if key.is_empty() {
        return vec![format!("{}: {}", t!("Драйвер", "Driver"), t!("не установлен", "not installed"))];
    }
    let path = format!(r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{key}");
    let fields = [
        (t!("Поставщик драйвера", "Driver provider"), "ProviderName"),
        (t!("Дата драйвера", "Driver date"), "DriverDate"),
        (t!("Версия драйвера", "Driver version"), "DriverVersion"),
        (t!("Файл INF", "INF file"), "InfPath"),
    ];
    fields.iter().filter_map(|(label, name)| winrust_common::reg::get_text(&path, name).filter(|v| !v.is_empty()).map(|v| format!("{label}: {v}"))).collect()
}

fn describe() {
    let s = selected_dev().map_or(String::new(), |d| {
        let status = if d.absent { t!("Не подключено", "Not connected").into() } else { problem_text(d.problem) };
        let mut lines = vec![
            d.name.clone(),
            String::new(),
            format!("{}: {}", t!("Состояние", "Status"), status),
            format!("{}: {}", t!("Изготовитель", "Manufacturer"), d.maker),
            format!("{}: {}", t!("Класс", "Class"), d.class),
        ];
        lines.extend(driver_info(&d));
        lines.push(format!("ID: {}", d.hwid));
        lines.join("\r\n")
    });
    set_text(ctl_h(1), &s);
}

fn change(h: HWND, enable: bool) {
    let Some(d) = selected_dev() else { return };
    if !enable {
        if PROTECTED.contains(&d.class.to_lowercase().as_str()) {
            return info(h, t!("Это устройство нужно самой системе, отключать его здесь нельзя", "Windows needs this device; it cannot be disabled here"));
        }
        if !confirm(h, &tf!("Отключить «{}»?", "Disable '{}'?", d.name)) {
            return;
        }
    }
    let mut p: SP_PROPCHANGE_PARAMS = unsafe { std::mem::zeroed() };
    p.ClassInstallHeader = SP_CLASSINSTALL_HEADER { cbSize: size_of::<SP_CLASSINSTALL_HEADER>() as u32, InstallFunction: DIF_PROPERTYCHANGE };
    p.StateChange = if enable { DICS_ENABLE } else { DICS_DISABLE };
    p.Scope = DICS_FLAG_GLOBAL;
    let ok = unsafe {
        SetupDiSetClassInstallParamsW(SET.get(), &d.data, &p.ClassInstallHeader, size_of::<SP_PROPCHANGE_PARAMS>() as u32) != 0 && SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, SET.get(), &d.data) != 0
    };
    if ok {
        load();
    } else {
        let code = std::io::Error::last_os_error();
        info(h, &format!("{code}\n\n{}", t!("Нужны права администратора: меню «Действие».", "Administrator rights are needed: see the Action menu.")));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Driver {
    Update,
    Rollback,
    Uninstall,
}

/// Windows' own driver calls (newdev.dll), so its wizard, checks and restore points apply.
fn driver(h: HWND, what: Driver) {
    let Some(d) = selected_dev() else { return };
    let protected = PROTECTED.contains(&d.class.to_lowercase().as_str()) && !d.absent;
    if what == Driver::Uninstall && protected {
        return info(h, t!("Это устройство нужно самой системе, удалять его здесь нельзя", "Windows needs this device; it cannot be removed here"));
    }
    let ask = match what {
        Driver::Update => None,
        Driver::Rollback => Some(tf!("Откатить драйвер «{}» к предыдущему?", "Roll '{}' back to its previous driver?", d.name)),
        Driver::Uninstall => Some(tf!("Удалить устройство «{}»?", "Remove the device '{}'?", d.name)),
    };
    if ask.is_some_and(|q| !confirm(h, &q)) {
        return;
    }
    let mut reboot = 0;
    let ok = unsafe {
        match what {
            Driver::Update => DiShowUpdateDevice(h, SET.get(), &d.data, 0, &mut reboot),
            Driver::Rollback => DiRollbackDriver(SET.get(), &d.data, h, 0, &mut reboot),
            Driver::Uninstall => DiUninstallDevice(h, SET.get(), &d.data, 0, &mut reboot),
        }
    } != 0;
    if !ok {
        let code = std::io::Error::last_os_error();
        // the wizard reports "cancelled" when it is just closed
        if code.raw_os_error() != Some(ERROR_CANCELLED as i32) {
            info(h, &format!("{code}\n\n{}", t!("Нужны права администратора: меню «Действие».", "Administrator rights are needed: see the Action menu.")));
        }
        return;
    }
    if reboot != 0 {
        info(h, t!("Изменения вступят в силу после перезагрузки", "The change takes effect after a restart"));
    }
    load();
}

/// Right-click on the tree: select the node under the cursor, then the Action menu's commands
/// (same ids, so WM_COMMAND does the work), greyed where they do not apply to this device.
fn context_menu(h: HWND, lp: LPARAM) {
    let tree = ctl_h(0);
    let (mut x, mut y) = (lp as i32 as i16 as i32, (lp >> 16) as i32 as i16 as i32);
    if (x, y) == (-1, -1) {
        // keyboard (Menu key / Shift+F10): at the selected node, else the tree's corner
        let mut r: RECT = unsafe { std::mem::zeroed() };
        // TVM_GETITEMRECT takes the item handle in the rectangle's first field, pointer-wide
        unsafe { *(&mut r as *mut RECT as *mut HTREEITEM) = tree_next(tree, TVGN_CARET, 0) };
        if send(tree, TVM_GETITEMRECT, 1, &mut r as *mut _ as isize) != 0 {
            x = r.left;
            y = r.bottom;
        } else {
            x = 0;
            y = 0;
        }
        let mut pt = POINT { x, y };
        unsafe { ClientToScreen(tree, &mut pt) };
        x = pt.x;
        y = pt.y;
    } else {
        let mut pt = POINT { x, y };
        unsafe { ScreenToClient(tree, &mut pt) };
        let mut hit: TVHITTESTINFO = unsafe { std::mem::zeroed() };
        hit.pt = pt;
        send(tree, TVM_HITTEST, 0, &mut hit as *mut _ as isize);
        if hit.hItem != 0 {
            send(tree, TVM_SELECTITEM, TVGN_CARET as usize, hit.hItem);
        }
    }
    let dev = selected_dev();
    let (present, disabled) = dev.as_ref().map_or((false, false), |d| (!d.absent, d.problem == 22));
    let items: [(usize, &str, bool); 11] = [
        (1, t!("Включить", "Enable"), present && disabled),
        (2, t!("Отключить…", "Disable…"), present && !disabled),
        (0, "", true),
        (6, t!("Обновить драйвер…", "Update driver…"), present),
        (7, t!("Откатить драйвер…", "Roll back driver…"), present),
        (8, t!("Удалить устройство…", "Uninstall device…"), dev.is_some()),
        (0, "", true),
        (9, t!("Показать или скрыть отсутствующие", "Show or hide absent devices"), true),
        (3, t!("Искать новое оборудование", "Scan for hardware changes"), true),
        (4, t!("Обновить\tF5", "Refresh\tF5"), true),
        (5, t!("Перезапустить от администратора", "Restart as administrator"), true),
    ];
    unsafe {
        let m = CreatePopupMenu();
        for (id, label, enabled) in items {
            let kind = MF_OWNERDRAW | if id == 0 { MF_SEPARATOR } else if enabled { 0 } else { MF_GRAYED };
            AppendMenuW(m, kind, id, crate::theme::add_menu_label(label) as *const u16);
        }
        crate::theme::menu_bg(m);
        let cmd = TrackPopupMenu(m, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, x, y, 0, h, null());
        DestroyMenu(m);
        if cmd != 0 {
            PostMessageW(h, WM_COMMAND, cmd as usize, 0);
        }
    }
}

fn rescan() {
    let mut root = 0;
    unsafe {
        if CM_Locate_DevNodeW(&mut root, null(), 0) == 0 {
            CM_Reenumerate_DevNode(root, CM_REENUMERATE_SYNCHRONOUS);
        }
    }
    load();
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let tree = tree(h, 1);
            let info = ctl(h, "EDIT", "", (ES_MULTILINE | ES_READONLY) as u32, WS_EX_CLIENTEDGE, 2);
            CTL.set([tree as isize, info as isize]);
            menu(h, &[(t!("Действие", "Action"), &[
                (1, t!("Включить", "Enable")),
                (2, t!("Отключить…", "Disable…")),
                (0, ""),
                (6, t!("Обновить драйвер…", "Update driver…")),
                (7, t!("Откатить драйвер…", "Roll back driver…")),
                (8, t!("Удалить устройство…", "Uninstall device…")),
                (0, ""),
                (9, t!("Показать или скрыть отсутствующие", "Show or hide absent devices")),
                (3, t!("Искать новое оборудование", "Scan for hardware changes")),
                (4, t!("Обновить\tF5", "Refresh\tF5")),
                (5, t!("Перезапустить от администратора", "Restart as administrator")),
            ])]);
            load();
        }
        WM_SIZE => {
            let (cx, cy) = client(h);
            place(ctl_h(0), 0, 0, cx * 3 / 5, cy);
            place(ctl_h(1), cx * 3 / 5, 0, cx - cx * 3 / 5, cy);
        }
        WM_NOTIFY => {
            if notification(lp) == (1, TVN_SELCHANGEDW) {
                describe();
            }
        }
        WM_CONTEXTMENU if wp as HWND == ctl_h(0) => {
            context_menu(h, lp);
        }
        // menu and keys only: a control with the same id (the path field, the details box) sends WM_COMMAND too
        WM_COMMAND if lp == 0 => match wp & 0xffff {
            1 => change(h, true),
            2 => change(h, false),
            3 => rescan(),
            4 => load(),
            5 => elevate(h, "devices"),
            6 => driver(h, Driver::Update),
            7 => driver(h, Driver::Rollback),
            8 => driver(h, Driver::Uninstall),
            9 => {
                HIDDEN.set(!HIDDEN.get());
                load();
            }
            _ => {}
        },
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
    0
}

pub fn run() {
    let h = window("wintools-devices", t!("Диспетчер устройств", "Device Manager"), 860, 600, proc, MAIN, 0);
    crate::gui::run(h, &[(false, VK_F5, 4)]);
}
