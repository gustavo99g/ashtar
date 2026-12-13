//! O overlay (`overlay/`, ADR 0039): abrir e fechar pelo atalho, a página dizer se tem algo a
//! mostrar, e as Configurações › Overlay.

use std::sync::Arc;

use tauri::State;

use super::run_blocking;
use crate::error::AppError;
use crate::overlay::settings::OverlayPrefs;
use crate::overlay::{Overlay, OverlayView, SettingsView};

/// O que as janelas sabem do overlay agora (o mesmo do evento `overlay:visible`).
#[tauri::command]
pub async fn overlay_view(overlay: State<'_, Arc<Overlay>>) -> Result<OverlayView, AppError> {
    Ok(overlay.view())
}

/// O atalho do overlay: abre com um jogo na frente, ou fecha. Fora de um jogo, nada.
#[tauri::command]
pub async fn overlay_toggle(overlay: State<'_, Arc<Overlay>>) -> Result<(), AppError> {
    let overlay = Arc::clone(&overlay);
    // O foco troca numa thread própria: o `AttachThreadInput` não deve prender o runtime.
    run_blocking(move || {
        overlay.toggle();
        Ok(())
    })
    .await
}

/// Fecha o overlay aberto (o Esc e o clique fora dos cartões) e devolve o foco ao jogo.
#[tauri::command]
pub async fn overlay_close(overlay: State<'_, Arc<Overlay>>) -> Result<(), AppError> {
    let overlay = Arc::clone(&overlay);
    run_blocking(move || {
        overlay.set_open(false);
        Ok(())
    })
    .await
}

/// A página do overlay diz se tem algo a mostrar no modo passivo; sem nada, a janela esconde.
#[tauri::command]
pub async fn overlay_content(
    overlay: State<'_, Arc<Overlay>>,
    content: bool,
) -> Result<(), AppError> {
    overlay.set_content(content);
    Ok(())
}

#[tauri::command]
pub async fn overlay_settings(overlay: State<'_, Arc<Overlay>>) -> Result<SettingsView, AppError> {
    Ok(overlay.settings_view())
}

/// Troca as preferências (tudo menos a lista de jogos).
#[tauri::command]
pub async fn overlay_set_settings(
    overlay: State<'_, Arc<Overlay>>,
    prefs: OverlayPrefs,
) -> Result<(), AppError> {
    let overlay = Arc::clone(&overlay);
    run_blocking(move || {
        overlay.set_prefs(prefs);
        Ok(())
    })
    .await
}

/// Liga ou desliga o overlay num jogo ou aplicativo da lista.
#[tauri::command]
pub async fn overlay_set_app_enabled(
    overlay: State<'_, Arc<Overlay>>,
    exe: String,
    enabled: bool,
) -> Result<(), AppError> {
    let overlay = Arc::clone(&overlay);
    run_blocking(move || {
        overlay.set_app_enabled(&exe, enabled);
        Ok(())
    })
    .await
}

/// Tira um jogo ou aplicativo da lista.
#[tauri::command]
pub async fn overlay_forget_app(
    overlay: State<'_, Arc<Overlay>>,
    exe: String,
) -> Result<(), AppError> {
    overlay.forget_app(&exe);
    Ok(())
}
