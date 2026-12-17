//! Testes de integração dos clipes (ADR 0040): o pedido, o envio para o R2 (de mentira), a mensagem
//! no #clipes, as falhas, os prazos, o espaço e a limpeza.

use std::path::PathBuf;
use std::sync::Arc;

use api::client_policy::ClientPolicy;
use api::clips::ClipStorage;
use api::db::{self, now};
use api::files::FileStore;
use api::identity::invites::{self, InviteKind};
use api::identity::{User, users};
use api::realtime::Audience;
use api::voice::ParticipantView;
use api::{AppState, app};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tower::ServiceExt;

struct Ctx {
    db: SqlitePool,
    router: Router,
    state: AppState,
    owner: User,
    owner_token: String,
    data_dir: PathBuf,
}

impl Drop for Ctx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

async fn setup_with(storage: Option<ClipStorage>, space: u64) -> Ctx {
    let db = db::connect_in_memory().await.unwrap();
    let owner = users::create_owner(&db, "Kid", now()).await.unwrap();
    let data_dir = std::env::temp_dir().join(format!("ashtar-clips-{}", uuid::Uuid::new_v4()));
    let mut state = AppState::new(db.clone(), "https://ashtar.test/");
    state.data_dir = data_dir.clone().into();
    state.files = Arc::new(FileStore::new(data_dir.join("files")));
    state.clips = storage.map(Arc::new);
    state.clips_space = space;
    let router = app(state.clone(), Arc::new(ClientPolicy::default()));
    let mut ctx = Ctx {
        db,
        router,
        state,
        owner,
        owner_token: String::new(),
        data_dir,
    };
    ctx.owner_token = join(&ctx, "Kid", 1, true).await;
    ctx
}

async fn setup() -> Ctx {
    setup_with(Some(ClipStorage::memory()), api::clips::DEFAULT_SPACE).await
}

fn storage(ctx: &Ctx) -> &ClipStorage {
    ctx.state.clips.as_deref().unwrap()
}

fn key(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}

async fn send(
    ctx: &Ctx,
    method: &str,
    uri: &str,
    token: Option<&str>,
    content_type: Option<&str>,
    body: Body,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if let Some(content_type) = content_type {
        request = request.header("content-type", content_type);
    }
    let response = ctx
        .router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, bytes.to_vec())
}

async fn call(
    ctx: &Ctx,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _, bytes) = send(
        ctx,
        method,
        uri,
        Some(token),
        body.as_ref().map(|_| "application/json"),
        body.map_or(Body::empty(), |b| Body::from(b.to_string())),
    )
    .await;
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn join(ctx: &Ctx, nick: &str, device: u8, owner: bool) -> String {
    let (kind, target) = if owner {
        (InviteKind::Recovery, Some(&ctx.owner))
    } else {
        (InviteKind::New, None)
    };
    let code = invites::create(&ctx.db, &ctx.owner, kind, target, 3600, 1, now())
        .await
        .unwrap()
        .code;
    let (status, _, bytes) = send(
        ctx,
        "POST",
        "/api/auth/redeem",
        None,
        Some("application/json"),
        Body::from(json!({ "code": code, "device_key": key(device), "nick": nick }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    body["token"].as_str().unwrap().to_owned()
}

async fn member_id(ctx: &Ctx, token: &str) -> String {
    let (_, me) = call(ctx, "GET", "/api/me", token, None).await;
    me["user"]["id"].as_str().unwrap().to_owned()
}

fn person(id: &str) -> ParticipantView {
    ParticipantView {
        user_id: id.into(),
        nick: id.into(),
        display_name: None,
        screen_sharing: false,
        avatar: None,
        ..ParticipantView::default()
    }
}

/// Kid (dono, transmite) e Ana (assiste), os dois na Sala.
async fn in_room(ctx: &Ctx) -> (String, String) {
    let ana = join(ctx, "ana", 2, false).await;
    let ana_id = member_id(ctx, &ana).await;
    ctx.state.hub.publish_voice_participants(
        "sala".into(),
        vec![person(&ctx.owner.id), person(&ana_id)],
        Audience::Everyone,
    );
    (ana, ana_id)
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR-resto-da-imagem";

async fn thumbnail(ctx: &Ctx, token: &str) -> String {
    let (status, _, body) = send(
        ctx,
        "POST",
        "/api/files?kind=attachment&name=capa.png&width=640&height=360",
        Some(token),
        Some("image/png"),
        Body::from(PNG.to_vec()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let body: Value = serde_json::from_slice(&body).unwrap();
    body["id"].as_str().unwrap().to_owned()
}

async fn request(ctx: &Ctx, token: &str, streamer: &str, seconds: i64) -> (StatusCode, Value) {
    call(
        ctx,
        "POST",
        "/api/clips",
        token,
        Some(json!({ "streamer_id": streamer, "seconds": seconds })),
    )
    .await
}

/// Do pedido ao #clipes: devolve o clipe pronto.
async fn full_clip(ctx: &Ctx, clipper: &str) -> Value {
    let (status, clip) = request(ctx, clipper, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::CREATED, "{clip}");
    let id = clip["id"].as_str().unwrap().to_owned();
    let (status, upload) = call(
        ctx,
        "POST",
        &format!("/api/clips/{id}/upload"),
        &ctx.owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    storage(ctx).put_for_test(&format!("clips/{id}.mp4"), 4_000_000);
    let capa = thumbnail(ctx, &ctx.owner_token).await;
    let (status, ready) = call(
        ctx,
        "POST",
        &format!("/api/clips/{id}/ready"),
        &ctx.owner_token,
        Some(json!({ "width": 1920, "height": 1080, "duration_ms": 60_000, "thumbnail": capa })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ready}");
    ready
}

#[tokio::test]
async fn o_clipe_vai_do_pedido_ao_canal_de_clipes() {
    let ctx = setup().await;
    let (ana, ana_id) = in_room(&ctx).await;
    let mut events = ctx.state.hub.subscribe();

    let (status, clip) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::CREATED, "{clip}");
    assert_eq!(clip["status"], "requested");
    assert_eq!(clip["clipper_id"], ana_id.as_str());
    let id = clip["id"].as_str().unwrap().to_owned();
    // Quem transmite recebe o pedido.
    let signal = events.recv().await.unwrap();
    let text = format!("{signal:?}");
    assert!(text.contains("clip.requested"), "{text}");

    // Só quem transmite pede o link de envio.
    let (status, _) = call(&ctx, "POST", &format!("/api/clips/{id}/upload"), &ana, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, upload) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/upload"),
        &ctx.owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(upload["url"], format!("memory://put/clips/{id}.mp4"));
    assert_eq!(upload["clip"]["status"], "uploading");

    // O `ready` sem o objeto no R2 é recusado.
    let ready = json!({ "width": 1920, "height": 1080, "duration_ms": 60_000 });
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/ready"),
        &ctx.owner_token,
        Some(ready.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    storage(&ctx).put_for_test(&format!("clips/{id}.mp4"), 4_000_000);
    let capa = thumbnail(&ctx, &ctx.owner_token).await;
    let (status, done) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/ready"),
        &ctx.owner_token,
        Some(json!({ "width": 1920, "height": 1080, "duration_ms": 60_000, "thumbnail": capa })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "ready");

    // A mensagem é de quem clipou, no #clipes, com o vídeo.
    let (_, page) = call(
        &ctx,
        "GET",
        "/api/channels/clipes/messages",
        &ctx.owner_token,
        None,
    )
    .await;
    let messages = page["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    let message = &messages[0];
    assert_eq!(message["id"], done["message_id"]);
    assert_eq!(message["author"]["id"], ana_id.as_str());
    assert_eq!(message["body"], "Clipe da transmissão de @Kid");
    let file = &message["attachments"][0];
    assert_eq!(file["kind"], "clip");
    assert_eq!(file["mime"], "video/mp4");
    assert_eq!(file["size"], 4_000_000);
    assert_eq!(file["name"], "clipe-Kid.mp4");
    assert_eq!(file["thumbnail_id"], capa.as_str());

    // O link do vídeo e o "Baixar" vão para o R2.
    let file_id = file["id"].as_str().unwrap();
    let (status, link) = call(
        &ctx,
        "POST",
        &format!("/api/files/{file_id}/link"),
        &ana,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(link["url"], format!("memory://get/clips/{id}.mp4"));
    let (status, headers, _) = send(
        &ctx,
        "GET",
        &format!("/api/files/{file_id}"),
        Some(&ana),
        None,
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        headers["location"].to_str().unwrap(),
        format!("memory://get/clips/{id}.mp4")
    );
}

#[tokio::test]
async fn so_clipa_quem_esta_na_mesma_sala_e_tem_a_permissao() {
    let ctx = setup().await;
    let ana = join(&ctx, "ana", 2, false).await;
    let ana_id = member_id(&ctx, &ana).await;

    // Ninguém na sala.
    let (status, _) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Na mesma sala, mas sem a permissão.
    ctx.state.hub.publish_voice_participants(
        "sala".into(),
        vec![person(&ctx.owner.id), person(&ana_id)],
        Audience::Everyone,
    );
    sqlx::query("DELETE FROM user_permissions WHERE user_id = ? AND permission = 'clipes.criar'")
        .bind(&ana_id)
        .execute(&ctx.db)
        .await
        .unwrap();
    let (status, _) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, me) = call(&ctx, "GET", "/api/me", &ana, None).await;
    assert_eq!(me["can_create_clips"], false);

    // Duração fora da faixa.
    let (status, _) = request(&ctx, &ctx.owner_token, &ctx.owner.id, 600).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // A própria transmissão vale.
    let (status, _) = request(&ctx, &ctx.owner_token, &ctx.owner.id, 30).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn quem_entra_pelo_convite_ja_clipa() {
    let ctx = setup().await;
    let ana = join(&ctx, "ana", 2, false).await;
    let (_, me) = call(&ctx, "GET", "/api/me", &ana, None).await;
    assert_eq!(me["can_create_clips"], true);
    assert_eq!(me["can_manage_clips"], false);
}

#[tokio::test]
async fn sem_o_r2_os_clipes_ficam_desligados() {
    let ctx = setup_with(None, api::clips::DEFAULT_SPACE).await;
    let (status, body) = request(&ctx, &ctx.owner_token, &ctx.owner.id, 30).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["kind"], "clips_off");
}

#[tokio::test]
async fn um_clipe_por_vez_e_a_falha_volta_para_quem_clipou() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let (_, clip) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    let id = clip["id"].as_str().unwrap().to_owned();

    let (status, _) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, failed) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/fail"),
        &ctx.owner_token,
        Some(json!({ "reason": "Essa transmissão não guarda clipes." })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["reason"], "Essa transmissão não guarda clipes.");
    let (_, seen) = call(&ctx, "GET", &format!("/api/clips/{id}"), &ana, None).await;
    assert_eq!(seen["status"], "failed");

    // Com o anterior encerrado, pode de novo.
    let (status, _) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn o_pedido_sem_resposta_vence() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let (_, clip) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    let id = clip["id"].as_str().unwrap().to_owned();

    let expired = api::clips::expire(&ctx.db, now() + 5).await.unwrap();
    assert!(expired.is_empty());
    let expired = api::clips::expire(&ctx.db, now() + api::clips::ANSWER_SECS + 1)
        .await
        .unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].id, id);
    assert!(
        expired[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("não respondeu")
    );
}

#[tokio::test]
async fn apagar_a_mensagem_apaga_o_clipe_do_r2() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let ready = full_clip(&ctx, &ana).await;
    let id = ready["id"].as_str().unwrap();
    let message_id = ready["message_id"].as_str().unwrap();
    let key = format!("clips/{id}.mp4");
    assert!(storage(&ctx).contains_for_test(&key));

    // Quem não escreveu e não gerencia os clipes não apaga.
    let bruno = join(&ctx, "bruno", 3, false).await;
    let (status, _) = call(
        &ctx,
        "DELETE",
        &format!("/api/messages/{message_id}"),
        &bruno,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Com "Gerenciar clipes", apaga.
    let bruno_id = member_id(&ctx, &bruno).await;
    sqlx::query("INSERT INTO user_permissions (user_id, permission, granted_at) VALUES (?, 'clipes.gerenciar', 0)")
        .bind(&bruno_id)
        .execute(&ctx.db)
        .await
        .unwrap();
    let (status, _) = call(
        &ctx,
        "DELETE",
        &format!("/api/messages/{message_id}"),
        &bruno,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let removed = api::clips::sweep(&ctx.db, storage(&ctx), now())
        .await
        .unwrap();
    assert_eq!(removed, 1);
    assert!(!storage(&ctx).contains_for_test(&key));
}

#[tokio::test]
async fn com_o_espaco_cheio_o_clipe_e_recusado() {
    let ctx = setup_with(Some(ClipStorage::memory()), 1_000_000).await;
    let (ana, _) = in_room(&ctx).await;
    full_clip(&ctx, &ana).await;
    let (status, body) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(body["kind"], "clips_full");
}

#[tokio::test]
async fn com_o_canal_arquivado_nao_clipa() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    sqlx::query("UPDATE channels SET archived_at = 1 WHERE id = 'clipes'")
        .execute(&ctx.db)
        .await
        .unwrap();
    let (status, body) = request(&ctx, &ana, &ctx.owner.id, 60).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["message"].as_str().unwrap().contains("arquivado"));
}

#[tokio::test]
async fn o_envio_de_clipe_pelo_post_de_arquivos_e_recusado() {
    let ctx = setup().await;
    let (status, _, _) = send(
        &ctx,
        "POST",
        "/api/files?kind=clip&name=x.mp4",
        Some(&ctx.owner_token),
        Some("video/mp4"),
        Body::from(vec![0u8; 16]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn em_desenvolvimento_o_clipe_fica_numa_pasta() {
    let dir = std::env::temp_dir().join(format!("ashtar-clips-dev-{}", uuid::Uuid::new_v4()));
    let ctx = setup_with(
        Some(ClipStorage::local(&dir, "https://ashtar.test")),
        api::clips::DEFAULT_SPACE,
    )
    .await;
    let (ana, _) = in_room(&ctx).await;
    let (_, clip) = request(&ctx, &ana, &ctx.owner.id, 30).await;
    let id = clip["id"].as_str().unwrap().to_owned();
    let (status, upload) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/upload"),
        &ctx.owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let url = upload["url"].as_str().unwrap();
    let path = url.strip_prefix("https://ashtar.test").unwrap().to_owned();
    assert!(path.starts_with("/api/clips/local/"), "{path}");

    // O PUT de quem transmite, sem o token da API.
    let video = b"mp4 de mentira".repeat(100);
    let (status, _, _) = send(&ctx, "PUT", &path, None, None, Body::from(video.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(dir.join(format!("clips/{id}.mp4")).exists());
    // O link de envio não serve para ler, e um token inventado não vale.
    let (status, _, _) = send(&ctx, "GET", &path, None, None, Body::empty()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(
        &ctx,
        "GET",
        "/api/clips/local/inventado",
        None,
        None,
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, done) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/ready"),
        &ctx.owner_token,
        Some(json!({ "width": 1280, "height": 720, "duration_ms": 30_000 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let (_, page) = call(
        &ctx,
        "GET",
        "/api/channels/clipes/messages",
        &ctx.owner_token,
        None,
    )
    .await;
    let file = &page["messages"][0]["attachments"][0];
    assert_eq!(file["size"], video.len());

    // O link do vídeo lê da pasta, com `Range`.
    let file_id = file["id"].as_str().unwrap();
    let (_, link) = call(
        &ctx,
        "POST",
        &format!("/api/files/{file_id}/link"),
        &ana,
        None,
    )
    .await;
    let read = link["url"]
        .as_str()
        .unwrap()
        .strip_prefix("https://ashtar.test")
        .unwrap()
        .to_owned();
    let mut request = Request::builder().method("GET").uri(&read);
    request = request.header("range", "bytes=0-2");
    let response = ctx
        .router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()["content-type"], "video/mp4");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], b"mp4");
    let _ = std::fs::remove_dir_all(dir);
}
