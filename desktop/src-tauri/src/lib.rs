//! Ponto de entrada da lib do app desktop (`desktop_lib`, ver `[lib] name` no
//! `Cargo.toml`). Registra os plugins, os comandos Tauri (em `commands/`) e o
//! estado gerenciado (o `ScreenShareManager`, criado no `setup`).
//!
//! Learn more about Tauri commands at <https://tauri.app/develop/calling-rust/>

// Todo bloco `unsafe` sem `// SAFETY: ...` vira aviso do clippy. A maior
// parte do FFI do projeto mora em `media::platform::win32`.
#![warn(clippy::undocumented_unsafe_blocks)]
// Fora do Windows (ADR 0041) a captura, o encoder, o overlay e os atalhos ficam na versão vazia:
// o que só eles usam vira código morto lá, de propósito. O CI do Windows continua pegando o que
// sobrar de verdade.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

mod activity;
mod api;
mod changelog;
mod commands;
mod deep_link;
#[cfg(target_os = "linux")]
mod desktop_entry;
mod error;
mod gpu;
mod identity;
#[cfg(target_os = "linux")]
mod layer;
mod log_bundle;
pub mod logging;
mod media;
mod notifications;
mod nvidia;
mod overlay;
mod permissions;
mod power;
#[cfg(target_os = "linux")]
mod shell;
mod shortcuts;
mod tray;
mod updater;
#[cfg(target_os = "linux")]
mod wayland;
mod webview_process;
mod window;

use tauri::{Manager, RunEvent};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};

/// O argumento com que o Windows abre o app quando ele inicia junto (Configurações › Aplicativo):
/// o app sobe direto na bandeja, sem mostrar a janela.
const TRAY_ARG: &str = "--tray";

/// O que a janela lembra entre aberturas: tamanho, posição e se estava maximizada.
const WINDOW_STATE: StateFlags = StateFlags::SIZE
    .union(StateFlags::POSITION)
    .union(StateFlags::MAXIMIZED);

/// O `amf-probe` (`examples/amf_probe.rs`): codifica `frames` quadros de teste pelo AMF da AMD e
/// grava o H.264 em `out`. Fica fora do app; existe só para validar o AMF numa placa.
#[cfg(target_os = "windows")]
#[doc(hidden)]
pub fn amf_probe(out: &std::path::Path, frames: u32) -> Result<String, String> {
    media::platform::amf::probe(out, frames).map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
pub use updater::package::run_installer;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run(log_file: logging::LateFile) {
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut context = tauri::generate_context!();
    #[cfg(target_os = "linux")]
    shell::prepare(&mut context);
    // Sem aceleração de hardware (Configurações › Aplicativo), o WebView2 nasce com `--disable-gpu`.
    let gpu_disabled = gpu::disabled_at_start(&context.config().identifier);
    std::env::set_var(
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        gpu::browser_args(gpu_disabled),
    );

    let builder = tauri::Builder::default();
    #[cfg(target_os = "linux")]
    let builder = builder.channel_interceptor(shell::forward_channel);

    let app = builder
        // O primeiro plugin: um segundo processo do app (aberto pelo link ou pelo menu Iniciar)
        // entrega os argumentos ao primeiro e fecha aqui, antes de os outros plugins rodarem.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            window::bring_to_front(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![TRAY_ARG]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(WINDOW_STATE)
                .build(),
        )
        // Fechar a janela esconde o app na bandeja; só o "Sair" da bandeja encerra (`tray.rs`).
        .on_window_event(tray::hide_on_close)
        .setup(move |app| {
            if let Err(error) = logging::attach_file(app.handle(), &log_file) {
                tracing::error!(%error, "não foi possível abrir o arquivo de log");
            }

            // A memória do encoder da placa (`media/encoder_memory.rs`) fica na pasta de dados.
            if let Ok(dir) = app.path().app_data_dir() {
                media::encoder_memory::set_data_dir(dir);
            }
            app.manage(commands::screen_share::create_manager(app.handle()));
            app.manage(commands::updater::create_auto_update(app.handle()));
            app.manage(commands::thumbnails::Thumbnails::default());
            app.manage(commands::black_watch::BlackWatches::default());
            #[cfg(target_os = "linux")]
            {
                desktop_entry::prepare(app.handle());
                wayland::start();
            }
            app.manage(shortcuts::start(app.handle()));
            app.manage(activity::Activity::start(app.handle()));
            power::watch_resume(app.handle());

            updater::spawn_periodic_check(app.handle().clone());
            deep_link::register_schemes(app);
            permissions::allow_media(app);
            webview_process::refresh(app.handle());
            tray::create(app);
            // A janela dos avisos nasce escondida e já carregada (`notifications.rs`).
            notifications::create(app);
            // O overlay (ADR 0039) nasce escondido; a tarefa dele decide quando aparece.
            app.manage(overlay::create(app));
            // A janela nasce invisível (`tauri.conf.json`) e só aparece aqui, a não ser que o app
            // tenha subido com o Windows: aí fica na bandeja, sem piscar na tela. O
            // `single-instance` traz a janela se a pessoa abrir o app de novo.
            let in_tray = std::env::args().any(|arg| arg == TRAY_ARG);
            // No Linux, a janela é a do Electron (`shell/`), que já abre visível ou escondida.
            #[cfg(target_os = "linux")]
            if shell::is_active() {
                return shell::start(app, in_tray);
            }
            if in_tray {
                tracing::info!("iniciado com o Windows: fica na bandeja");
            } else {
                window::bring_to_front(app.handle());
            }
            Ok(())
        })
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::screen_share::list_capture_sources,
            commands::screen_share::pick_capture_source,
            commands::screen_share::list_share_audio_apps,
            commands::screen_share::screen_share_start,
            commands::screen_share::screen_share_update,
            commands::screen_share::screen_share_stop,
            commands::screen_share::screen_share_reconnect,
            commands::thumbnails::thumbnails_start,
            commands::thumbnails::thumbnails_update,
            commands::thumbnails::thumbnails_stop,
            commands::updater::pending_update,
            commands::updater::install_update,
            commands::updater::check_for_update,
            commands::updater::set_update_channel,
            commands::updater::update_command,
            commands::updater::check_for_update_now,
            commands::app::whats_new,
            commands::app::open_log_dir,
            commands::app::logs_bundle,
            commands::app::tray_share_state,
            commands::app::autostart_enabled,
            commands::app::set_autostart,
            commands::app::hardware_acceleration,
            commands::app::set_hardware_acceleration,
            commands::app::restart_app,
            commands::app::set_stage_fullscreen,
            commands::notifications::notification_show,
            commands::notifications::notification_layout,
            commands::notifications::notification_open,
            commands::notifications::notification_ring,
            commands::notifications::notification_answer,
            commands::notifications::set_app_badge,
            commands::overlay::overlay_view,
            commands::overlay::overlay_toggle,
            commands::overlay::overlay_close,
            commands::overlay::overlay_content,
            commands::overlay::overlay_settings,
            commands::overlay::overlay_set_settings,
            commands::overlay::overlay_set_app_enabled,
            commands::overlay::overlay_forget_app,
            commands::files::file_download,
            commands::identity::login,
            commands::identity::redeem,
            commands::identity::account_marker,
            commands::presence::idle_seconds,
            commands::shortcuts::shortcuts_set,
            commands::shortcuts::shortcuts_record,
            commands::shortcuts::shortcuts_input,
            commands::shortcuts::shortcuts_status,
            commands::activity::activity_state,
            commands::activity::activity_settings,
            commands::activity::set_activity_enabled,
            commands::activity::set_game_hidden,
            commands::activity::add_game,
            commands::activity::remove_game,
            commands::activity::activity_windows,
            commands::activity::activity_programs,
            commands::activity::activity_detectable_etag,
            commands::activity::activity_set_detectable,
            commands::clips::clip_cut,
            commands::clips::clip_upload,
            commands::clips::clip_discard,
            commands::clips::clip_trim,
            commands::screenshot::screenshot_source,
            commands::screenshot::screenshot_image,
            commands::screenshot::open_screenshot_dir,
            commands::black_watch::black_watch_start,
            commands::black_watch::black_watch_stop
        ])
        .build(context)
        .expect("error while running tauri application");

    // Antes do `run()`: a janela nasce no começo dele, e o window-state grava o arquivo nessa hora.
    let first_open = !window::has_saved_state(app.handle());

    app.run(move |app, event| match event {
        // A janela já existe (e o `setup` já rodou): na primeira abertura, cabe no monitor.
        // No Linux a janela é a do Electron, que guarda o próprio tamanho.
        RunEvent::Ready if first_open && cfg!(windows) => window::fit_to_monitor(app),
        RunEvent::ExitRequested { .. } => {
            // O plugin grava o tamanho da janela no `RunEvent::Exit`, mas o instalador da
            // atualização encerra o processo antes dele. Por isso a gravação vem aqui, antes.
            if let Err(error) = app.save_window_state(WINDOW_STATE) {
                tracing::warn!(%error, "não foi possível gravar o tamanho da janela");
            }
            app.state::<updater::AutoUpdate>().install_on_exit();
        }
        RunEvent::Exit => logging::flush(app),
        _ => {}
    });
}
