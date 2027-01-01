//! O overlay (ADR 0039): uma terceira janela, por cima de jogos e aplicativos em tela cheia, sem
//! injeção. Ela não entra no processo do jogo, não engancha o DirectX nem lê memória: para o
//! anti-cheat, é uma janela qualquer do Windows. Por isso não aparece na tela cheia **exclusiva**.
//!
//! - `decide.rs`: quando aparece (lógica pura);
//! - `settings.rs`: o `overlay.json`;
//! - `windows.rs`: o que se pergunta e pede ao Windows.
//!
//! **A janela** ([`create`]) nasce escondida no `setup`, com o rótulo [`LABEL`], e carrega a
//! página `overlay.html` uma vez só. Sem borda, transparente, sempre no topo, fora da barra de
//! tarefas, do Alt+Tab e de toda captura de tela (`WDA_EXCLUDEFROMCAPTURE`: quem assiste vê só o
//! jogo). Ela ocupa o monitor do jogo inteiro; quem desenha os cartões nos cantos é a página.
//!
//! **Dois modos.** No passivo, a janela deixa o mouse passar e não pega o foco: o jogo recebe tudo.
//! Aberto pelo atalho ([`Overlay::toggle`]), ela recebe o mouse e o teclado e toma o foco; ao
//! fechar, o foco volta à janela do jogo, guardada ao abrir.
//!
//! **Quando aparece:** a tarefa ([`Overlay::run`]) olha a janela em primeiro plano a cada
//! [`TICK`] e pergunta ao `decide.rs`. A janela só fica visível com um alvo **e** algo para
//! mostrar (a página diz pelo `overlay_content`): sem voz e sem aviso, ela fica escondida e não
//! custa nada ao jogo.
//!
//! **Quem manda é a janela principal** (decisão 15): ela publica o resumo da voz e da transmissão
//! direto para o overlay (`overlay:state`, pelo `emitTo` do JavaScript) e recebe dele os pedidos
//! (`overlay:action`). Aqui só passam o alvo ([`VISIBLE_EVENT`]), as notificações
//! ([`NOTIFICATION_EVENT`]) e as configurações ([`SETTINGS_EVENT`]).

mod decide;
#[cfg(target_os = "linux")]
mod linux;
pub mod settings;
#[cfg(windows)]
mod windows;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tauri::{
    App, AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindowBuilder,
};
use tracing::{info, warn};

use self::decide::{Context, Foreground, Target, Verdict};
use self::settings::{OverlayApp, OverlayPrefs, OverlaySettings};

#[cfg(windows)]
use self::windows as platform;

/// Fora do Windows não há `HWND`: no Linux, quem mostra a janela é o `layer.rs` ([`Overlay::arrange`]).
#[cfg(not(windows))]
mod platform {
    pub fn exclusive_fullscreen() -> bool {
        false
    }

    pub fn set_no_activate(_hwnd: isize, _no_activate: bool) {}

    pub fn take_focus(_hwnd: isize) -> bool {
        false
    }

    pub fn give_focus(_hwnd: isize) -> bool {
        false
    }
}

/// O rótulo da janela do overlay.
pub const LABEL: &str = "overlay";

/// O evento do alvo do overlay, para todas as janelas: `OverlayView`.
pub const VISIBLE_EVENT: &str = "overlay:visible";

/// O evento que leva um cartão de notificação ao overlay (o mesmo JSON da janela dos avisos).
pub const NOTIFICATION_EVENT: &str = "overlay:notification";

/// O evento das configurações novas, para o overlay redesenhar.
pub const SETTINGS_EVENT: &str = "overlay:settings";

/// De quanto em quanto tempo a tarefa olha a janela em primeiro plano (decisão 11).
const TICK: Duration = Duration::from_millis(500);

/// O que as janelas sabem do overlay agora.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayView {
    /// Há um jogo ou aplicativo com o overlay (a janela pode estar escondida, sem nada a mostrar).
    pub active: bool,
    /// Aberto pelo atalho.
    pub open: bool,
    /// O nome do jogo ou do aplicativo.
    pub name: Option<String>,
    pub exe: Option<String>,
    /// O processo: o Transmitir do overlay acha a janela dele no seletor.
    pub pid: Option<u32>,
    pub game: bool,
    /// A primeira vez deste jogo nesta sessão do app: a dica do atalho aparece.
    pub first: bool,
}

/// As configurações, como o app recebe.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    #[serde(flatten)]
    pub prefs: OverlayPrefs,
    pub apps: Vec<OverlayApp>,
}

#[derive(Default)]
struct Runtime {
    target: Option<Target>,
    open: bool,
    /// A página tem algo a mostrar.
    content: bool,
    /// A janela está visível (o que foi pedido por último).
    shown: bool,
    /// Os `.exe` que já ganharam a dica nesta sessão.
    greeted: HashSet<String>,
    first: bool,
    /// O que foi mandado por último.
    view: OverlayView,
}

/// O estado gerenciado pelo Tauri.
pub struct Overlay {
    app: AppHandle,
    file: PathBuf,
    settings: Mutex<OverlaySettings>,
    runtime: Mutex<Runtime>,
}

/// Cria a janela do overlay, escondida. Falhar só deixa o app sem overlay (`false`).
fn create_window(app: &App) -> bool {
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("overlay.html".into()))
        .title("Ashtar overlay")
        .inner_size(1.0, 1.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build();
    match built {
        Ok(window) => {
            #[cfg(target_os = "linux")]
            if !crate::layer::adopt(&window, crate::layer::OVERLAY) {
                warn!("o compositor não tem o layer-shell: sem overlay");
                return false;
            }
            crate::media::focus::exclude_from_capture(&window, true);
            apply_mode(&window, false);
            true
        }
        Err(error) => {
            warn!(%error, "não foi possível criar a janela do overlay");
            false
        }
    }
}

/// Cria o overlay: a janela e a tarefa dele.
///
/// No Linux, a tarefa só roda num compositor com o `layer-shell` (ADR 0042). O estado existe sempre,
/// porque os comandos das Configurações usam.
pub fn create(app: &App) -> Arc<Overlay> {
    let created = create_window(app);
    let dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("ashtar"));
    let file = dir.join("overlay.json");
    let overlay = Arc::new(Overlay {
        app: app.handle().clone(),
        settings: Mutex::new(OverlaySettings::load(&file)),
        file,
        runtime: Mutex::new(Runtime::default()),
    });
    if cfg!(not(windows)) && !created {
        return overlay;
    }
    let task = Arc::clone(&overlay);
    if let Err(error) = std::thread::Builder::new()
        .name("overlay".into())
        .spawn(move || task.run())
    {
        warn!(%error, "não foi possível começar a tarefa do overlay");
    }
    overlay
}

fn hwnd_of(window: &tauri::WebviewWindow) -> Option<isize> {
    #[cfg(windows)]
    {
        window.hwnd().ok().map(|hwnd| hwnd.0 as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

/// O mouse e o foco do modo: no passivo, o mouse passa e o clique não pega o foco; aberto, a
/// janela recebe tudo. O `WS_EX_NOACTIVATE` vai depois do resto: o Tauri refaz o estilo da janela
/// quando muda o mouse ou mostra a janela, e levaria o nosso junto.
///
/// No Linux é o [`Overlay::arrange`]: mexer no mouse de uma janela escondida derruba o `tao`.
fn apply_mode(window: &tauri::WebviewWindow, open: bool) {
    if cfg!(target_os = "linux") {
        return;
    }
    if let Err(error) = window.set_ignore_cursor_events(!open) {
        warn!(%error, open, "não foi possível trocar o mouse do overlay");
    }
    if let Some(hwnd) = hwnd_of(window) {
        platform::set_no_activate(hwnd, !open);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |at| at.as_millis() as i64)
}

impl Overlay {
    fn settings(&self) -> MutexGuard<'_, OverlaySettings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn runtime(&self) -> MutexGuard<'_, Runtime> {
        self.runtime.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, settings: &OverlaySettings) {
        if let Err(error) = settings.save(&self.file) {
            warn!(%error, "não foi possível gravar o overlay.json");
        }
    }

    fn window(&self) -> Option<tauri::WebviewWindow> {
        self.app.get_webview_window(LABEL)
    }

    fn run(&self) {
        loop {
            self.tick();
            std::thread::sleep(TICK);
        }
    }

    /// Uma volta: a janela em primeiro plano, o veredito e o efeito.
    fn tick(&self) {
        #[cfg(target_os = "linux")]
        if self.keeps_open() {
            return;
        }
        let foreground = self.foreground();
        let verdict = self.judge(foreground.as_ref());
        match verdict {
            Verdict::Keep => {}
            Verdict::None => self.set_target(None),
            Verdict::Show(target) => {
                self.remember(&target, false);
                self.set_target(Some(target));
            }
            Verdict::Exclusive(target) => {
                self.remember(&target, true);
                self.set_target(None);
            }
            Verdict::Disabled(target) => {
                // Continua na lista (com a chave desligada), como o mais recente.
                self.remember(&target, false);
                self.set_target(None);
            }
        }
    }

    #[cfg(windows)]
    fn foreground(&self) -> Option<Foreground> {
        platform::foreground()
    }

    #[cfg(target_os = "linux")]
    fn foreground(&self) -> Option<Foreground> {
        linux::foreground(&self.app.config().identifier)
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn foreground(&self) -> Option<Foreground> {
        None
    }

    #[cfg(target_os = "linux")]
    fn keeps_open(&self) -> bool {
        let runtime = self.runtime();
        runtime.open
            && runtime
                .target
                .as_ref()
                .is_some_and(|target| linux::keeps_open(target.hwnd))
    }

    /// No Linux, a janela inteira de uma vez: se aparece, em que monitor e quem recebe o mouse.
    #[cfg(target_os = "linux")]
    fn arrange(&self, runtime: &Runtime) {
        let corner = runtime
            .target
            .as_ref()
            .map_or((0, 0), |target| (target.monitor.left, target.monitor.top));
        crate::layer::place_overlay(&self.app, runtime.shown, runtime.open, corner);
    }

    fn judge(&self, foreground: Option<&Foreground>) -> Verdict {
        let game = foreground.and_then(|window| {
            self.app
                .try_state::<Arc<crate::activity::Activity>>()
                .and_then(|activity| activity.game_of(window.pid, &window.exe))
        });
        let main_hwnd = self
            .app
            .get_webview_window("main")
            .and_then(|window| hwnd_of(&window));
        let settings = self.settings();
        let context = Context {
            settings: &settings,
            game,
            exclusive: foreground.is_some() && platform::exclusive_fullscreen(),
            own_pid: std::process::id(),
            main_hwnd,
        };
        decide::judge(foreground, &context)
    }

    /// Anota o jogo na lista das configurações.
    fn remember(&self, target: &Target, exclusive: bool) {
        let mut settings = self.settings();
        if settings.saw(&target.exe, &target.name, target.game, exclusive, now_ms()) {
            if exclusive {
                info!(app = %target.name, "tela cheia exclusiva: o overlay não aparece");
            }
            self.save(&settings);
        }
    }

    /// Troca o alvo: muda a janela de monitor, mostra ou esconde e avisa as janelas.
    fn set_target(&self, target: Option<Target>) {
        let mut runtime = self.runtime();
        let same = match (&runtime.target, &target) {
            (Some(old), Some(new)) => old.hwnd == new.hwnd && old.monitor == new.monitor,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(target) = &target {
            info!(app = %target.name, jogo = target.game, "overlay ativo");
            runtime.first = runtime.greeted.insert(target.exe.to_ascii_lowercase());
            #[cfg(not(target_os = "linux"))]
            if let Some(window) = self.window() {
                let monitor = target.monitor;
                let placed = window
                    .set_position(PhysicalPosition::new(monitor.left, monitor.top))
                    .and_then(|()| {
                        window.set_size(PhysicalSize::new(monitor.width(), monitor.height()))
                    });
                if let Err(error) = placed {
                    warn!(%error, "não foi possível pôr o overlay no monitor do jogo");
                }
            }
        } else {
            runtime.first = false;
            if runtime.open {
                // O jogo fechou ou saiu da frente com o overlay aberto: fecha sem devolver o foco.
                runtime.open = false;
                self.passive();
            }
        }
        runtime.target = target;
        self.refresh(&mut runtime);
    }

    /// Mostra ou esconde a janela pelo estado, e avisa as janelas se o que elas sabem mudou.
    fn refresh(&self, runtime: &mut Runtime) {
        let show = runtime.target.is_some() && (runtime.content || runtime.open);
        #[cfg(target_os = "linux")]
        {
            // O alvo novo pode estar em outro monitor, e abrir muda o mouse e o teclado.
            if show || show != runtime.shown {
                runtime.shown = show;
                self.arrange(runtime);
            }
        }
        #[cfg(not(target_os = "linux"))]
        if show != runtime.shown {
            if let Some(window) = self.window() {
                let result = if show { window.show() } else { window.hide() };
                if let Err(error) = result {
                    warn!(%error, show, "não foi possível mostrar ou esconder o overlay");
                }
                apply_mode(&window, runtime.open);
            }
            runtime.shown = show;
        }
        let view = OverlayView {
            active: runtime.target.is_some(),
            open: runtime.open,
            name: runtime.target.as_ref().map(|target| target.name.clone()),
            exe: runtime.target.as_ref().map(|target| target.exe.clone()),
            pid: runtime.target.as_ref().map(|target| target.pid),
            game: runtime.target.as_ref().is_some_and(|target| target.game),
            first: runtime.first,
        };
        if view != runtime.view {
            runtime.view.clone_from(&view);
            if let Err(error) = self.app.emit(VISIBLE_EVENT, &view) {
                warn!(%error, "não foi possível avisar o estado do overlay");
            }
        }
    }

    /// A janela volta ao modo passivo: o mouse passa e o clique não pega o foco.
    fn passive(&self) {
        if let Some(window) = self.window() {
            apply_mode(&window, false);
        }
    }

    // --- O que os comandos pedem ---

    pub fn view(&self) -> OverlayView {
        self.runtime().view.clone()
    }

    /// O atalho: abre (com um jogo na frente) ou fecha. Fora de um jogo, não faz nada.
    pub fn toggle(&self) {
        let open = self.runtime().open;
        self.set_open(!open);
    }

    pub fn set_open(&self, open: bool) {
        let mut runtime = self.runtime();
        if runtime.open == open {
            return;
        }
        let Some(target) = runtime.target.clone() else {
            return;
        };
        let Some(window) = self.window() else {
            return;
        };
        runtime.open = open;
        if open {
            // Mostra antes de pegar o foco: uma janela escondida não vem para a frente.
            self.refresh(&mut runtime);
            apply_mode(&window, true);
            if let Some(hwnd) = hwnd_of(&window) {
                if !platform::take_focus(hwnd) {
                    warn!("o Windows não deu o foco ao overlay aberto");
                }
            }
            info!(app = %target.name, "overlay aberto");
        } else {
            self.passive();
            self.refresh(&mut runtime);
            platform::give_focus(target.hwnd);
            info!("overlay fechado");
        }
    }

    /// A página diz se tem algo a mostrar no modo passivo.
    pub fn set_content(&self, content: bool) {
        let mut runtime = self.runtime();
        if runtime.content != content {
            runtime.content = content;
            self.refresh(&mut runtime);
        }
    }

    /// Leva um cartão de notificação ao overlay, se ele está ativo e com as notificações ligadas.
    /// Devolve se levou (aí a janela dos avisos não mostra).
    pub fn notify(&self, card: &serde_json::Value) -> bool {
        if !self.settings().prefs.notifications || self.runtime().target.is_none() {
            return false;
        }
        match self.app.emit_to(LABEL, NOTIFICATION_EVENT, card) {
            Ok(()) => true,
            Err(error) => {
                warn!(%error, "não foi possível levar o aviso ao overlay");
                false
            }
        }
    }

    pub fn settings_view(&self) -> SettingsView {
        let settings = self.settings();
        SettingsView {
            prefs: settings.prefs.clone(),
            apps: settings.apps.clone(),
        }
    }

    fn changed(&self) {
        let view = self.settings_view();
        if let Err(error) = self.app.emit(SETTINGS_EVENT, &view) {
            warn!(%error, "não foi possível avisar as configurações do overlay");
        }
    }

    pub fn set_prefs(&self, prefs: OverlayPrefs) {
        {
            let mut settings = self.settings();
            settings.set_prefs(prefs);
            self.save(&settings);
        }
        self.changed();
        // A chave geral desligada esconde na hora, sem esperar a volta.
        self.tick();
    }

    pub fn set_app_enabled(&self, exe: &str, enabled: bool) {
        {
            let mut settings = self.settings();
            settings.set_app_enabled(exe, enabled);
            self.save(&settings);
        }
        self.changed();
        self.tick();
    }

    pub fn forget_app(&self, exe: &str) {
        {
            let mut settings = self.settings();
            settings.forget_app(exe);
            self.save(&settings);
        }
        self.changed();
    }
}
