//! A API do Ashtar como biblioteca: o servidor (`main.rs`) e o `admin`
//! (`src/bin/admin.rs`) usam as mesmas regras e o mesmo banco.

pub mod audit;
pub mod avatar;
pub mod calls;
pub mod chat;
pub mod client_policy;
pub mod clips;
pub mod db;
pub mod download;
pub mod error;
pub mod files;
pub mod games;
pub mod identity;
pub mod limiter;
pub mod logs;
pub mod moderation;
pub mod previews;
pub mod realtime;
pub mod routes;
pub mod secret;
pub mod sounds;
pub mod timeout;
pub mod voice;

use std::sync::Arc;

use axum::{
    Json, Router, middleware,
    routing::{delete, get, patch, post, put},
};
use serde::Serialize;
use sqlx::SqlitePool;
use tower_http::cors::CorsLayer;

use client_policy::ClientPolicy;
use download::DownloadLink;
use identity::invites::InviteKind;
use limiter::{AttemptLimiter, SendLimiter, SoundLimiter};
use livekit_api::access_token::TokenVerifier;
use livekit_api::webhooks::WebhookReceiver;
use realtime::Hub;

/// Estado compartilhado pelas rotas. Clonar é barato: o pool e os `Arc` só
/// contam referências.
#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub limiter: Arc<AttemptLimiter>,
    /// O limite de envio do chat, por pessoa.
    pub send_limiter: Arc<SendLimiter>,
    /// O limite dos sons do soundboard, por pessoa (ADR 0037).
    pub sound_limiter: Arc<SoundLimiter>,
    /// O tempo real: os WebSockets abertos, os tickets e quem está online.
    pub hub: Arc<Hub>,
    /// Confere a assinatura do webhook do LiveKit. `None` sem as chaves no
    /// ambiente: a rota responde 503.
    pub webhook: Option<Arc<WebhookReceiver>>,
    /// O endereço público da API (`PUBLIC_URL`), sem a barra final. Monta o
    /// link dos convites.
    pub public_url: Arc<str>,
    /// O instalador do "Baixar para Windows", lido do `latest.json`.
    pub download: Arc<DownloadLink>,
    /// Quanto a ligação toca antes de virar perdida ([`calls::RING_TIMEOUT`];
    /// os testes usam menos).
    pub ring_timeout: std::time::Duration,
    /// Quanto quem foi movido tem para trocar de sala sozinho
    /// ([`routes::voice::MOVE_GRACE`]; os testes usam menos).
    pub move_grace: std::time::Duration,
    /// A pasta dos dados: os logs enviados e os backups ([`logs::data_dir_from_env`]; os testes
    /// usam uma temporária).
    pub data_dir: Arc<std::path::Path>,
    /// Quando a API subiu, para o "no ar há" do Painel.
    pub started_at: i64,
    /// Onde ficam os bytes dos arquivos (ADR 0031).
    pub files: Arc<files::FileStore>,
    /// Quando o dono foi avisado do disco cheio pela última vez (no máximo uma vez por dia).
    pub disk_alerted_at: Arc<std::sync::atomic::AtomicI64>,
    /// As regras da busca das prévias de link (a VPS só vai a endereços públicos).
    pub previews: Arc<previews::Guard>,
    /// A lista de jogos detectáveis do Discord, buscada uma vez por dia (ADR 0033).
    pub games: Arc<games::DetectableGames>,
    /// A chave dos links curtos do vídeo, sorteada a cada vez que a API sobe (um link vale 10
    /// minutos: reiniciar só faz o app pedir outro).
    pub link_key: Arc<[u8; 32]>,
    /// O bucket dos clipes no R2 (ADR 0040). `None` sem as variáveis `R2_*`: os clipes ficam
    /// desligados (503).
    pub clips: Option<Arc<clips::ClipStorage>>,
    /// A pasta dos rascunhos dos clipes, no disco do servidor (`clip-drafts/` na pasta dos dados):
    /// o clipe chega aqui e espera quem clipou escolher o trecho. Ligada junto com `clips`.
    pub clip_drafts: Option<Arc<clips::ClipStorage>>,
    /// O teto do espaço dos clipes (`CLIPS_MAX_BYTES`, padrão 9 GB).
    pub clips_space: u64,
    /// Quando o dono foi avisado do espaço dos clipes cheio (no máximo uma vez por dia).
    pub clips_alerted_at: Arc<std::sync::atomic::AtomicI64>,
}

impl AppState {
    pub fn new(db: SqlitePool, public_url: &str) -> Self {
        Self {
            db,
            limiter: Arc::new(AttemptLimiter::default_for_api()),
            send_limiter: Arc::new(SendLimiter::default_for_chat()),
            sound_limiter: Arc::new(SoundLimiter::default_for_sounds()),
            hub: Arc::new(Hub::default()),
            webhook: TokenVerifier::new()
                .ok()
                .map(|verifier| Arc::new(WebhookReceiver::new(verifier))),
            public_url: public_url.trim_end_matches('/').into(),
            download: Arc::new(DownloadLink::default()),
            ring_timeout: calls::RING_TIMEOUT,
            move_grace: routes::voice::MOVE_GRACE,
            data_dir: logs::data_dir_from_env().into(),
            started_at: db::now(),
            files: Arc::new(files::FileStore::from_env(&logs::data_dir_from_env())),
            disk_alerted_at: Arc::new(std::sync::atomic::AtomicI64::new(0)),
            previews: Arc::new(previews::Guard::default()),
            games: Arc::new(games::DetectableGames::open(&logs::data_dir_from_env())),
            link_key: Arc::new({
                let mut key = [0u8; 32];
                getrandom::fill(&mut key).expect("o sistema deveria fornecer bytes aleatórios");
                key
            }),
            clips: clips::ClipStorage::from_env().map(Arc::new),
            clip_drafts: None,
            clips_space: clips::space_from_env(),
            clips_alerted_at: Arc::new(std::sync::atomic::AtomicI64::new(0)),
        }
    }

    /// O link que a pessoa abre: `/invite/CÓDIGO` ou `/recovery/CÓDIGO`.
    pub fn invite_link(&self, kind: InviteKind, code: &str) -> String {
        let path = match kind {
            InviteKind::New => "invite",
            InviteKind::Recovery => "recovery",
        };
        format!("{}/{path}/{code}", self.public_url)
    }
}

/// De quanto em quanto tempo a API limpa os arquivos não usados e olha o disco (ADR 0031).
pub const FILE_MAINTENANCE_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Uma rodada da manutenção dos arquivos: apaga os não usados há 24 horas e, com o disco acima de
/// 80%, avisa o dono (no máximo uma vez por dia).
pub async fn maintain_files(state: &AppState) {
    let now = db::now();
    if let Err(error) = audit::sweep(&state.db, now).await {
        eprintln!("limpeza do registro: {error}");
    }
    if let Err(error) = previews::sweep(&state.db, &state.files, now).await {
        eprintln!("limpeza das prévias: {error}");
    }
    if let Some(storage) = &state.clips {
        match clips::sweep(&state.db, storage, state.clip_drafts.as_deref(), now).await {
            Ok(0) => {}
            Ok(n) => println!("Clipes apagados do R2: {n}"),
            Err(error) => eprintln!("limpeza dos clipes: {error}"),
        }
    }
    match files::sweep(&state.db, &state.files, now).await {
        Ok(0) => {}
        Ok(n) => println!("Arquivos não usados apagados: {n}"),
        Err(error) => eprintln!("limpeza dos arquivos: {error}"),
    }
    let Some(disk) =
        routes::admin::disk(state.files.root()).or_else(|| routes::admin::disk(&state.data_dir))
    else {
        return;
    };
    let last = state
        .disk_alerted_at
        .load(std::sync::atomic::Ordering::Relaxed);
    if !files::disk_alert(disk.free_bytes, disk.total_bytes, last, now) {
        return;
    }
    if let Ok(Some(owner)) = identity::users::find_owner(&state.db).await {
        state
            .disk_alerted_at
            .store(now, std::sync::atomic::Ordering::Relaxed);
        state.hub.publish_to(
            &[owner.id],
            &realtime::ServerEvent::DiskAlert {
                free_bytes: disk.free_bytes,
                total_bytes: disk.total_bytes,
            },
        );
    }
}

/// Uma rodada dos prazos dos clipes (ADR 0040, decisão 12): o que passou do prazo vira `failed`,
/// e quem clipou e quem transmite recebem o `clip.updated`.
pub async fn watch_clips(state: &AppState) {
    match clips::expire(&state.db, state.clip_drafts.as_deref(), db::now()).await {
        Ok(expired) => {
            for clip in expired {
                routes::clips::notify(state, &clip);
            }
        }
        Err(error) => eprintln!("prazos dos clipes: {error}"),
    }
}

#[derive(Serialize)]
struct HealthResponse {
    status: String,
    version: String,
    message: String,
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Monta todas as rotas. O `/health` e as páginas do convite ficam fora da
/// `ClientPolicy`: quem as abre é o navegador, não o app.
pub fn app(state: AppState, policy: Arc<ClientPolicy>) -> Router {
    let pages = Router::new()
        .route("/invite/{code}", get(routes::pages::invite))
        .route("/recovery/{code}", get(routes::pages::recovery))
        .route("/invite.png", get(routes::pages::icon))
        .route("/download", get(routes::pages::download))
        .with_state(state.clone());

    let api = Router::new()
        .route("/voice/token", post(routes::voice::voice_token))
        .route("/voice/participants", get(routes::voice::participants))
        .route("/voice/screen-token", post(routes::voice::screen_token))
        .route("/voice/test-token", post(routes::voice::test_token))
        .route(
            "/voice/state",
            put(routes::voice::voice_state).delete(routes::voice::leave_voice_state),
        )
        .route("/voice/move", post(routes::voice::move_member))
        .route("/voice/disconnect", post(routes::voice::disconnect_member))
        .route(
            "/voice/moderation/{id}/mute",
            put(routes::moderation::mute).delete(routes::moderation::unmute),
        )
        .route(
            "/voice/moderation/{id}/deafen",
            put(routes::moderation::deafen).delete(routes::moderation::undeafen),
        )
        .route(
            "/voice/moderation/{id}/sounds",
            put(routes::moderation::block_sounds).delete(routes::moderation::unblock_sounds),
        )
        .route("/voice/sounds/{id}/play", post(routes::sounds::play))
        .route(
            "/voice/moderation/{id}/camera-off",
            post(routes::moderation::camera_off),
        )
        .route(
            "/voice/moderation/{id}/stop-share",
            post(routes::moderation::stop_share),
        )
        .route("/stream-devices", get(routes::stream_devices::list))
        .route(
            "/stream-devices/pair-code",
            post(routes::stream_devices::pair_code),
        )
        .route(
            "/stream-devices/{id}",
            patch(routes::stream_devices::rename).delete(routes::stream_devices::unlink),
        )
        .route(
            "/stream-devices/{id}/stop",
            post(routes::stream_devices::stop),
        )
        .route("/auth/redeem", post(routes::auth::redeem))
        .route("/auth/login", post(routes::auth::login))
        .route("/me", get(routes::auth::me).patch(routes::auth::update_me))
        .route("/me/status", put(routes::auth::set_status))
        .route(
            "/me/avatar",
            put(routes::auth::set_avatar).delete(routes::auth::remove_avatar),
        )
        .route("/me/avatars", get(routes::auth::list_avatars))
        .route("/me/avatars/{id}", delete(routes::auth::delete_avatar))
        .route(
            "/invites",
            get(routes::invites::list).post(routes::invites::create),
        )
        .route(
            "/sounds",
            get(routes::sounds::list).post(routes::sounds::create),
        )
        .route("/sounds/mine", get(routes::sounds::mine))
        .route("/sounds/pending", get(routes::sounds::pending))
        .route("/sounds/history", get(routes::sounds::history))
        .route(
            "/sounds/{id}",
            patch(routes::sounds::update).delete(routes::sounds::delete),
        )
        .route("/sounds/{id}/approve", post(routes::sounds::approve))
        .route("/clips", post(routes::clips::create))
        .route("/clips/{id}", get(routes::clips::get))
        .route("/clips/{id}/upload", post(routes::clips::upload))
        .route("/clips/{id}/ready", post(routes::clips::ready))
        .route("/clips/drafts", get(routes::clips::my_drafts))
        .route("/clips/{id}/draft", get(routes::clips::draft))
        .route(
            "/clips/{id}/publish-upload",
            post(routes::clips::publish_upload),
        )
        .route("/clips/{id}/publish", post(routes::clips::publish))
        .route("/clips/{id}/discard", post(routes::clips::discard))
        .route("/clips/{id}/fail", post(routes::clips::fail))
        .route("/sounds/{id}/reject", post(routes::sounds::reject))
        .route("/invites/{code}", get(routes::invites::preview))
        .route("/invites/card/{code}", get(routes::invites::card))
        .route("/invites/{id}/revoke", post(routes::invites::revoke))
        .route("/members", get(routes::members::list))
        .route("/members/{id}", delete(routes::members::remove))
        .route(
            "/members/{id}/permissions",
            get(routes::members::permissions),
        )
        .route("/members/{id}/beta", put(routes::members::set_beta))
        .route(
            "/members/{id}/permissions/{key}",
            put(routes::members::set_permission),
        )
        .route("/members/{id}/unlink", post(routes::members::unlink))
        .route(
            "/members/{id}/recovery-invite",
            post(routes::members::recovery_invite),
        )
        .route(
            "/channels/{id}/messages",
            get(routes::messages::list).post(routes::messages::send),
        )
        .route(
            "/messages/{id}",
            patch(routes::messages::edit).delete(routes::messages::delete),
        )
        .route(
            "/messages/{id}/pin",
            put(routes::messages::pin).delete(routes::messages::unpin),
        )
        .route("/channels/{id}/pins", get(routes::messages::pins))
        .route("/search", get(routes::messages::search))
        .route(
            "/emojis",
            get(routes::emojis::list).post(routes::emojis::create),
        )
        .route(
            "/emojis/{id}",
            patch(routes::emojis::rename).delete(routes::emojis::delete),
        )
        .route("/channels/{id}/files", get(routes::messages::channel_files))
        .route(
            "/messages/{id}/previews",
            delete(routes::messages::hide_previews),
        )
        .route(
            "/messages/{id}/reactions/{emoji}",
            put(routes::messages::react).delete(routes::messages::unreact),
        )
        .route("/channels/{id}/read", put(routes::read::mark_read))
        .route("/channels/{id}/mute", put(routes::read::set_muted))
        .route("/read-all", post(routes::read::mark_all_read))
        .route("/people", get(routes::people::list))
        .route("/dms", get(routes::dms::list).post(routes::dms::open))
        .route("/dms/{id}/call", post(routes::calls::start))
        .route("/dms/{id}/call/accept", post(routes::calls::accept))
        .route("/dms/{id}/call/decline", post(routes::calls::decline))
        .route("/dms/{id}/call/cancel", post(routes::calls::cancel))
        .route("/dms/{id}/call/end", post(routes::calls::end))
        .route(
            "/channels",
            get(routes::channels::list).post(routes::channels::create),
        )
        .route("/channels/archived", get(routes::channels::archived))
        .route("/channels/layout", put(routes::channels::set_layout))
        .route("/channels/{id}", patch(routes::channels::update))
        .route("/channels/{id}/archive", post(routes::channels::archive))
        .route(
            "/channels/{id}/unarchive",
            post(routes::channels::unarchive),
        )
        .route("/categories", post(routes::channels::create_category))
        .route("/categories/{id}", patch(routes::channels::rename_category))
        .route(
            "/categories/{id}/archive",
            post(routes::channels::archive_category),
        )
        .route(
            "/categories/{id}/unarchive",
            post(routes::channels::unarchive_category),
        )
        .route("/realtime/ticket", post(routes::realtime::ticket))
        .route("/logs", get(routes::logs::list))
        .route("/logs/{id}", get(routes::logs::download))
        .route("/logs/{id}/entries", get(routes::logs::entries))
        .route("/logs/{id}/entry", get(routes::logs::entry))
        .route("/admin/status", get(routes::admin::status))
        .route("/admin/audit", get(routes::admin::audit))
        .route("/games/detectable", get(routes::games::detectable))
        .route("/files/{id}", get(routes::files::download))
        .route("/files/{id}/link", post(routes::files::link))
        .layer(middleware::from_fn_with_state(
            timeout::REQUEST_TIMEOUT,
            timeout::limit,
        ))
        // O envio dos logs sobe um arquivo: tem mais tempo.
        .merge(
            Router::new()
                .route("/logs", post(routes::logs::upload))
                .layer(middleware::from_fn_with_state(
                    timeout::UPLOAD_TIMEOUT,
                    timeout::limit,
                )),
        )
        // O arquivo do chat: até 100 MB, com 10 minutos.
        .merge(
            Router::new()
                .route("/files", post(routes::files::upload))
                .layer(middleware::from_fn_with_state(
                    timeout::FILE_UPLOAD_TIMEOUT,
                    timeout::limit,
                )),
        )
        .layer(middleware::from_fn_with_state(
            policy,
            client_policy::enforce,
        ))
        .with_state(state.clone());
    // Fora da `ClientPolicy`: o WebSocket do navegador não manda cabeçalho, e o
    // webhook vem do LiveKit. Cada um confere quem chama do seu jeito. O aparelho de
    // transmissão (ADR 0038) tem versão própria, que não segue a do app.
    let outside_policy = Router::new()
        .route("/api/realtime", get(routes::realtime::connect))
        .route(
            "/api/stream-devices/hello",
            get(routes::stream_devices::hello),
        )
        .route(
            "/api/stream-devices/pair",
            post(routes::stream_devices::pair),
        )
        .route("/api/stream-devices/self", get(routes::stream_devices::me))
        .route(
            "/api/stream-devices/self/screen-token",
            post(routes::stream_devices::screen_token),
        )
        // Os clipes da tela do aparelho (ADR 0040): ele pergunta, corta e envia como o app.
        .route(
            "/api/stream-devices/self/clips",
            get(routes::clips::device_pending),
        )
        .route(
            "/api/stream-devices/self/clips/{id}/upload",
            post(routes::clips::device_upload),
        )
        .route(
            "/api/stream-devices/self/clips/{id}/cover",
            post(routes::clips::device_cover),
        )
        .route(
            "/api/stream-devices/self/clips/{id}/ready",
            post(routes::clips::device_ready),
        )
        .route(
            "/api/stream-devices/self/clips/{id}/fail",
            post(routes::clips::device_fail),
        )
        // O `<video>` do app abre este link direto, sem o cabeçalho da versão: a assinatura confere.
        .route("/api/files/{id}/stream", get(routes::files::stream))
        // Os clipes numa pasta, em desenvolvimento: o link leva o token, e o PUT vem do Rust.
        .route(
            "/api/clips/local/{token}",
            get(routes::clips::local_get).put(routes::clips::local_put),
        )
        .route("/webhooks/livekit", post(routes::webhooks::livekit))
        .with_state(state);

    Router::new()
        .route("/health", get(health))
        .nest("/api", api)
        .merge(pages)
        .merge(outside_policy)
        .layer(CorsLayer::permissive())
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: String::from("OK"),
        version: String::from(VERSION),
        message: String::from("Server is running"),
    })
}
