//! O que o overlay pergunta e pede ao Windows: a janela em primeiro plano com o retângulo dela e o
//! do monitor, se há um jogo em tela cheia exclusiva, o estilo que não pega o foco e a troca de
//! foco entre o overlay aberto e o jogo.

use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Shell::{
            SHQueryUserNotificationState, QUERY_USER_NOTIFICATION_STATE,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        },
        WindowsAndMessaging::{
            BringWindowToTop, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
            GetWindowThreadProcessId, IsWindow, SetForegroundWindow, SetWindowLongPtrW,
            GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    },
};

use super::decide::{Foreground, Rect};

fn rect(value: RECT) -> Rect {
    Rect {
        left: value.left,
        top: value.top,
        right: value.right,
        bottom: value.bottom,
    }
}

/// A janela em primeiro plano, com o processo, a classe, o retângulo e o monitor.
pub fn foreground() -> Option<Foreground> {
    // SAFETY: sem pré-condições; pode devolver nulo (nenhuma janela em foco).
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: aceita um `HWND` que acabou de fechar (devolve 0); `pid` é uma variável local.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return None;
    }
    let mut window = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `window` é uma variável local; um `HWND` que fechou só faz a chamada falhar.
    if unsafe { GetWindowRect(hwnd, &mut window) } == 0 {
        return None;
    }
    // SAFETY: com `MONITOR_DEFAULTTONEAREST` a função sempre devolve um monitor.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    // SAFETY: `MONITORINFO` é POD; zerado é um valor válido, e o `cbSize` vai certo abaixo.
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    // SAFETY: `info` vive até o fim da função e leva o `cbSize` que a API pede.
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let mut class = [0u16; 128];
    // SAFETY: o buffer tem 128 posições, e a função escreve no máximo isso.
    let length = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    let exe = crate::activity::window_exe(hwnd as usize as u64)?;
    Some(Foreground {
        hwnd: hwnd as isize,
        pid,
        exe,
        class,
        rect: rect(window),
        monitor: rect(info.rcMonitor),
    })
}

/// Se o Windows diz que um app roda em tela cheia exclusiva do Direct3D.
pub fn exclusive_fullscreen() -> bool {
    let mut state: QUERY_USER_NOTIFICATION_STATE = 0;
    // SAFETY: a função só escreve no `state`, que vive até o fim do bloco.
    let result = unsafe { SHQueryUserNotificationState(&mut state) };
    result == 0 && state == QUNS_RUNNING_D3D_FULL_SCREEN
}

/// Liga ou desliga o `WS_EX_NOACTIVATE` (com o `WS_EX_TOOLWINDOW`, que tira a janela do Alt+Tab):
/// ligado, clicar não tira o foco do jogo.
pub fn set_no_activate(hwnd: isize, no_activate: bool) {
    let hwnd = hwnd as HWND;
    // SAFETY: `hwnd` é a janela do overlay, criada pelo Tauri; um valor inválido só faz as
    // chamadas devolverem zero.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let flags = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
        let next = if no_activate {
            style | flags
        } else {
            (style & !(WS_EX_NOACTIVATE as isize)) | WS_EX_TOOLWINDOW as isize
        };
        if next != style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

/// Traz `hwnd` para a frente com o foco. O Windows só deixa trocar o foco a quem está em primeiro
/// plano; para o overlay aberto pelo atalho (o jogo em primeiro plano), a fila de entrada da
/// janela da frente é ligada à desta thread durante a troca, o caminho de sempre.
pub fn take_focus(hwnd: isize) -> bool {
    let hwnd = hwnd as HWND;
    // SAFETY: todas aceitam qualquer `HWND` (uma janela que fechou só faz falhar); o
    // `AttachThreadInput` é desfeito antes de sair.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return false;
        }
        let front = GetForegroundWindow();
        let front_thread = if front.is_null() {
            0
        } else {
            GetWindowThreadProcessId(front, std::ptr::null_mut())
        };
        let me = GetCurrentThreadId();
        let attached =
            front_thread != 0 && front_thread != me && AttachThreadInput(me, front_thread, 1) != 0;
        BringWindowToTop(hwnd);
        let ok = SetForegroundWindow(hwnd) != 0;
        if attached {
            AttachThreadInput(me, front_thread, 0);
        }
        ok
    }
}

/// Devolve o foco a `hwnd` (o jogo), com o overlay em primeiro plano.
pub fn give_focus(hwnd: isize) -> bool {
    let hwnd = hwnd as HWND;
    // SAFETY: aceitam qualquer `HWND`; uma janela que fechou só faz falhar.
    unsafe { IsWindow(hwnd) != 0 && SetForegroundWindow(hwnd) != 0 }
}
