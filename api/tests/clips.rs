//! Testes de integração dos clipes (ADR 0040): o pedido, o rascunho na pasta do servidor (de
//! mentira), o editor de quem clipou, o envio para o R2 (de mentira), a mensagem no #clipes, as
//! falhas, os prazos, o espaço e a limpeza.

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
    let drafts = storage.as_ref().map(|_| ClipStorage::memory());
    setup_parts(storage, drafts, space).await
}

async fn setup_parts(storage: Option<ClipStorage>, drafts: Option<ClipStorage>, space: u64) -> Ctx {
    let db = db::connect_in_memory().await.unwrap();
    let owner = users::create_owner(&db, "Kid", now()).await.unwrap();
    let data_dir = std::env::temp_dir().join(format!("ashtar-clips-{}", uuid::Uuid::new_v4()));
    let mut state = AppState::new(db.clone(), "https://ashtar.test/");
    state.data_dir = data_dir.clone().into();
    state.files = Arc::new(FileStore::new(data_dir.join("files")));
    state.clips = storage.map(Arc::new);
    state.clip_drafts = drafts.map(Arc::new);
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

fn drafts(ctx: &Ctx) -> &ClipStorage {
    ctx.state.clip_drafts.as_deref().unwrap()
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

/// Do pedido ao rascunho: quem transmite manda os 2 minutos para a pasta do servidor.
async fn draft_clip(ctx: &Ctx, clipper: &str) -> String {
    let (status, clip) = request(ctx, clipper, &ctx.owner.id, 120).await;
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
    drafts(ctx).put_for_test(&format!("drafts/{id}.mp4"), 8_000_000);
    let (status, ready) = call(
        ctx,
        "POST",
        &format!("/api/clips/{id}/ready"),
        &ctx.owner_token,
        Some(json!({ "width": 1920, "height": 1080, "duration_ms": 120_000 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ready}");
    assert_eq!(ready["status"], "draft");
    id
}

/// Do rascunho ao #clipes: quem clipou manda o trecho para o R2 e publica.
async fn publish_clip(ctx: &Ctx, clipper: &str, id: &str, title: Option<&str>) -> Value {
    let (status, upload) = call(
        ctx,
        "POST",
        &format!("/api/clips/{id}/publish-upload"),
        clipper,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    storage(ctx).put_for_test(&format!("clips/{id}.mp4"), 4_000_000);
    let capa = thumbnail(ctx, clipper).await;
    let (status, done) = call(
        ctx,
        "POST",
        &format!("/api/clips/{id}/publish"),
        clipper,
        Some(json!({
            "width": 1920, "height": 1080, "duration_ms": 45_000, "thumbnail": capa, "title": title,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    done
}

/// Do pedido ao #clipes: devolve o clipe pronto.
async fn full_clip(ctx: &Ctx, clipper: &str) -> Value {
    let id = draft_clip(ctx, clipper).await;
    publish_clip(ctx, clipper, &id, None).await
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
    // O rascunho vai para a pasta do servidor, não para o R2.
    assert_eq!(upload["url"], format!("memory://put/drafts/{id}.mp4"));
    assert_eq!(upload["clip"]["status"], "uploading");

    // O `ready` sem o rascunho na pasta é recusado.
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

    drafts(&ctx).put_for_test(&format!("drafts/{id}.mp4"), 8_000_000);
    let (status, draft) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/ready"),
        &ctx.owner_token,
        Some(ready),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["status"], "draft");
    assert_eq!(draft["duration_ms"], 60_000);
    assert!(draft["draft_until"].as_i64().unwrap() >= now() + api::clips::DRAFT_SECS - 5);
    assert!(!storage(&ctx).contains_for_test(&format!("clips/{id}.mp4")));

    // Nada no #clipes ainda; o rascunho aparece só para quem clipou.
    let (_, page) = call(
        &ctx,
        "GET",
        "/api/channels/clipes/messages",
        &ctx.owner_token,
        None,
    )
    .await;
    assert!(page["messages"].as_array().unwrap().is_empty());
    let (status, mine) = call(&ctx, "GET", "/api/clips/drafts", &ana, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mine.as_array().unwrap().len(), 1);
    assert_eq!(mine[0]["id"], id.as_str());
    let (_, theirs) = call(&ctx, "GET", "/api/clips/drafts", &ctx.owner_token, None).await;
    assert!(theirs.as_array().unwrap().is_empty());

    // O link do rascunho, para o editor: só de quem clipou.
    let (status, _) = call(
        &ctx,
        "GET",
        &format!("/api/clips/{id}/draft"),
        &ctx.owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, link) = call(&ctx, "GET", &format!("/api/clips/{id}/draft"), &ana, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(link["url"], format!("memory://get/drafts/{id}.mp4"));

    // Publicar sem pedir o link do R2 é recusado; quem transmite não publica.
    let publish = json!({ "width": 1920, "height": 1080, "duration_ms": 42_500 });
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish"),
        &ana,
        Some(publish.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish-upload"),
        &ctx.owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, upload) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish-upload"),
        &ana,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    assert_eq!(upload["url"], format!("memory://put/clips/{id}.mp4"));
    assert_eq!(upload["clip"]["status"], "publishing");

    // O `publish` sem o trecho no R2 é recusado.
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish"),
        &ana,
        Some(publish),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    storage(&ctx).put_for_test(&format!("clips/{id}.mp4"), 4_000_000);
    let capa = thumbnail(&ctx, &ana).await;
    let (status, done) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish"),
        &ana,
        Some(json!({
            "width": 1920, "height": 1080, "duration_ms": 42_500, "thumbnail": capa,
            "title": "  Que jogada  ",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "ready");
    assert_eq!(done["title"], "Que jogada");
    // O rascunho sai da pasta.
    assert!(!drafts(&ctx).contains_for_test(&format!("drafts/{id}.mp4")));
    let (_, mine) = call(&ctx, "GET", "/api/clips/drafts", &ana, None).await;
    assert!(mine.as_array().unwrap().is_empty());

    // A mensagem é de quem clipou, no #clipes, com o vídeo e o título.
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
    assert_eq!(message["body"], "Que jogada\nClipe da transmissão de @Kid");
    let file = &message["attachments"][0];
    assert_eq!(file["kind"], "clip");
    assert_eq!(file["mime"], "video/mp4");
    assert_eq!(file["size"], 4_000_000);
    assert_eq!(file["name"], "clipe-Kid.mp4");
    assert_eq!(file["duration_ms"], 42_500);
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

    let expired = api::clips::expire(&ctx.db, Some(drafts(&ctx)), now() + 5)
        .await
        .unwrap();
    assert!(expired.is_empty());
    let expired = api::clips::expire(
        &ctx.db,
        Some(drafts(&ctx)),
        now() + api::clips::ANSWER_SECS + 1,
    )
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

    let removed = api::clips::sweep(&ctx.db, storage(&ctx), Some(drafts(&ctx)), now())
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

/// O caminho do link de uma pasta, sem o endereço público.
fn local_path(url: &Value) -> String {
    let url = url.as_str().unwrap();
    let path = url.strip_prefix("https://ashtar.test").unwrap().to_owned();
    assert!(path.starts_with("/api/clips/local/"), "{path}");
    path
}

#[tokio::test]
async fn em_desenvolvimento_o_clipe_fica_numa_pasta() {
    let dir = std::env::temp_dir().join(format!("ashtar-clips-dev-{}", uuid::Uuid::new_v4()));
    let ctx = setup_parts(
        Some(ClipStorage::local(
            dir.join("clips-dev"),
            "https://ashtar.test",
        )),
        Some(ClipStorage::local(
            dir.join("clip-drafts"),
            "https://ashtar.test",
        )),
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
    let path = local_path(&upload["url"]);

    // O PUT de quem transmite, sem o token da API, vai para a pasta dos rascunhos.
    let draft = b"rascunho de mentira".repeat(100);
    let (status, _, _) = send(&ctx, "PUT", &path, None, None, Body::from(draft.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(dir.join(format!("clip-drafts/drafts/{id}.mp4")).exists());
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
    assert_eq!(done["status"], "draft");

    // O editor lê o rascunho da pasta, com `Range`.
    let (_, link) = call(&ctx, "GET", &format!("/api/clips/{id}/draft"), &ana, None).await;
    let read = local_path(&link["url"]);
    let request = Request::builder()
        .method("GET")
        .uri(&read)
        .header("range", "bytes=0-7");
    let response = ctx
        .router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], b"rascunho");

    // Quem clipou manda o trecho para a pasta dos clipes e publica.
    let (_, upload) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish-upload"),
        &ana,
        None,
    )
    .await;
    let path = local_path(&upload["url"]);
    let video = b"mp4 de mentira".repeat(50);
    let (status, _, _) = send(&ctx, "PUT", &path, None, None, Body::from(video.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(dir.join(format!("clips-dev/clips/{id}.mp4")).exists());
    let (status, done) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish"),
        &ana,
        Some(json!({ "width": 1280, "height": 720, "duration_ms": 12_000 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(!dir.join(format!("clip-drafts/drafts/{id}.mp4")).exists());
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
    let read = local_path(&link["url"]);
    let request = Request::builder()
        .method("GET")
        .uri(&read)
        .header("range", "bytes=0-2");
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

#[tokio::test]
async fn quem_clipou_ve_o_rascunho_chegando() {
    let dir = std::env::temp_dir().join(format!("ashtar-clips-prog-{}", uuid::Uuid::new_v4()));
    let ctx = setup_parts(
        Some(ClipStorage::memory()),
        Some(ClipStorage::local(&dir, "https://ashtar.test")),
        api::clips::DEFAULT_SPACE,
    )
    .await;
    let (ana, _) = in_room(&ctx).await;
    let (_, clip) = request(&ctx, &ana, &ctx.owner.id, 120).await;
    let id = clip["id"].as_str().unwrap().to_owned();
    let (_, upload) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/upload"),
        &ctx.owner_token,
        None,
    )
    .await;
    let path = local_path(&upload["url"]);
    let mut events = ctx.state.hub.subscribe();
    let draft = vec![7u8; 4096];
    let request = Request::builder()
        .method("PUT")
        .uri(&path)
        .header("content-length", draft.len());
    let response = ctx
        .router
        .clone()
        .oneshot(request.body(Body::from(draft)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        seen.push(format!("{event:?}"));
    }
    let progress = seen
        .iter()
        .find(|text| text.contains("clip.progress"))
        .unwrap_or_else(|| panic!("{seen:?}"));
    assert!(progress.contains(&id), "{progress}");
    assert!(progress.contains("4096"), "{progress}");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn o_rascunho_descartado_sai_da_pasta() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let id = draft_clip(&ctx, &ana).await;
    let key = format!("drafts/{id}.mp4");
    assert!(drafts(&ctx).contains_for_test(&key));

    // Quem transmite não descarta o rascunho de outro.
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/discard"),
        &ctx.owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, gone) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/discard"),
        &ana,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(gone["status"], "discarded");
    assert!(!drafts(&ctx).contains_for_test(&key));
    let (_, mine) = call(&ctx, "GET", "/api/clips/drafts", &ana, None).await;
    assert!(mine.as_array().unwrap().is_empty());
    let (status, _) = call(&ctx, "GET", &format!("/api/clips/{id}/draft"), &ana, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish-upload"),
        &ana,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn descartar_enquanto_chega_nao_deixa_o_arquivo_para_tras() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let (_, clip) = request(&ctx, &ana, &ctx.owner.id, 120).await;
    let id = clip["id"].as_str().unwrap().to_owned();
    call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/upload"),
        &ctx.owner_token,
        None,
    )
    .await;
    let (status, gone) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/discard"),
        &ana,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(gone["status"], "discarded");
    // O `PUT` de quem transmite termina depois do descarte; o `ready` é recusado.
    let key = format!("drafts/{id}.mp4");
    drafts(&ctx).put_for_test(&key, 8_000_000);
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/ready"),
        &ctx.owner_token,
        Some(json!({ "width": 1920, "height": 1080, "duration_ms": 120_000 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // A limpeza apaga o que chegou.
    api::clips::sweep(
        &ctx.db,
        storage(&ctx),
        Some(drafts(&ctx)),
        now() + api::clips::UPLOAD_SECS + 1,
    )
    .await
    .unwrap();
    assert!(!drafts(&ctx).contains_for_test(&key));
}

#[tokio::test]
async fn o_rascunho_vence_em_24_horas() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let id = draft_clip(&ctx, &ana).await;
    let key = format!("drafts/{id}.mp4");

    let expired = api::clips::expire(&ctx.db, Some(drafts(&ctx)), now() + 3600)
        .await
        .unwrap();
    assert!(expired.is_empty());
    let expired = api::clips::expire(
        &ctx.db,
        Some(drafts(&ctx)),
        now() + api::clips::DRAFT_SECS + 1,
    )
    .await
    .unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].id, id);
    assert!(expired[0].reason.as_deref().unwrap().contains("24 horas"));
    assert!(!drafts(&ctx).contains_for_test(&key));
}

#[tokio::test]
async fn o_envio_do_trecho_parado_volta_a_rascunho() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let id = draft_clip(&ctx, &ana).await;
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("/api/clips/{id}/publish-upload"),
        &ana,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let expired = api::clips::expire(
        &ctx.db,
        Some(drafts(&ctx)),
        now() + api::clips::UPLOAD_SECS + 1,
    )
    .await
    .unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].status, api::clips::ClipStatus::Draft);
    // O rascunho continua, e dá para publicar.
    assert!(drafts(&ctx).contains_for_test(&format!("drafts/{id}.mp4")));
    let done = publish_clip(&ctx, &ana, &id, Some("De novo")).await;
    assert_eq!(done["status"], "ready");
}

#[tokio::test]
async fn cada_pessoa_guarda_ate_5_rascunhos() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    for _ in 0..api::clips::MAX_DRAFTS {
        draft_clip(&ctx, &ana).await;
    }
    let (status, body) = request(&ctx, &ana, &ctx.owner.id, 120).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["message"].as_str().unwrap().contains("rascunhos"));
    // Kid ainda clipa: o limite é de cada um.
    let (status, _) = request(&ctx, &ctx.owner_token, &ctx.owner.id, 120).await;
    assert_eq!(status, StatusCode::CREATED);
}

/// Pareia um aparelho de Kid (ADR 0038): devolve o id e a sessão dele.
async fn paired_device(ctx: &Ctx) -> (String, String) {
    let (status, body) = call(
        ctx,
        "POST",
        "/api/stream-devices/pair-code",
        &ctx.owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let code = body["code"].as_str().unwrap().to_owned();
    let (status, _, bytes) = send(
        ctx,
        "POST",
        "/api/stream-devices/pair",
        None,
        Some("application/json"),
        Body::from(json!({ "code": code, "name": "Odin 3" }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let paired: Value = serde_json::from_slice(&bytes).unwrap();
    (
        paired["device"]["id"].as_str().unwrap().to_owned(),
        paired["token"].as_str().unwrap().to_owned(),
    )
}

const JPEG: &[u8] = b"\xff\xd8\xff\xe0\x00\x10JFIF-resto-da-imagem";

#[tokio::test]
async fn o_aparelho_corta_e_envia_o_clipe_da_tela_dele() {
    let ctx = setup().await;
    let (ana, ana_id) = in_room(&ctx).await;
    let (device, odin) = paired_device(&ctx).await;
    let pending = "/api/stream-devices/self/clips";

    // Um aparelho que não é de Kid não serve.
    let (status, _) = call(
        &ctx,
        "POST",
        "/api/clips",
        &ana,
        Some(json!({ "streamer_id": ctx.owner.id, "device_id": "outro", "seconds": 30 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, clip) = call(
        &ctx,
        "POST",
        "/api/clips",
        &ana,
        Some(json!({ "streamer_id": ctx.owner.id, "device_id": device, "seconds": 30 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{clip}");
    assert_eq!(clip["device_id"], device.as_str());
    let id = clip["id"].as_str().unwrap().to_owned();

    // O aparelho acha o pedido; a sessão do app não entra nas rotas dele.
    let (status, list) = call(&ctx, "GET", pending, &odin, None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id.as_str());
    let (status, _) = call(&ctx, "GET", pending, &ctx.owner_token, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, upload) = call(&ctx, "POST", &format!("{pending}/{id}/upload"), &odin, None).await;
    assert_eq!(status, StatusCode::OK, "{upload}");
    assert_eq!(upload["clip"]["status"], "uploading");
    let (_, list) = call(&ctx, "GET", pending, &odin, None).await;
    assert!(list.as_array().unwrap().is_empty());
    drafts(&ctx).put_for_test(&format!("drafts/{id}.mp4"), 3_000_000);

    // A capa: só JPEG.
    let (status, _, _) = send(
        &ctx,
        "POST",
        &format!("{pending}/{id}/cover?width=640&height=360"),
        Some(&odin),
        Some("image/jpeg"),
        Body::from(PNG.to_vec()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _, bytes) = send(
        &ctx,
        "POST",
        &format!("{pending}/{id}/cover?width=640&height=360"),
        Some(&odin),
        Some("image/jpeg"),
        Body::from(JPEG.to_vec()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cover: Value = serde_json::from_slice(&bytes).unwrap();

    let (status, ready) = call(
        &ctx,
        "POST",
        &format!("{pending}/{id}/ready"),
        &odin,
        Some(json!({ "width": 1920, "height": 1080, "duration_ms": 30_000, "thumbnail": cover["id"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ready}");
    assert_eq!(ready["status"], "draft");

    // Daqui em diante é igual ao do computador: quem clipou edita e publica.
    let done = publish_clip(&ctx, &ana, &id, None).await;
    let (_, page) = call(&ctx, "GET", "/api/channels/clipes/messages", &ana, None).await;
    let message = &page["messages"][0];
    assert_eq!(message["id"], done["message_id"]);
    assert_eq!(message["author"]["id"], ana_id.as_str());
    assert_eq!(message["attachments"][0]["kind"], "clip");
}

#[tokio::test]
async fn o_aparelho_so_mexe_nos_clipes_da_tela_dele() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let (_, odin) = paired_device(&ctx).await;

    // O clipe da tela do computador de Kid não é do aparelho.
    let (status, clip) = request(&ctx, &ana, &ctx.owner.id, 30).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = clip["id"].as_str().unwrap().to_owned();
    let base = "/api/stream-devices/self/clips";
    let (_, list) = call(&ctx, "GET", base, &odin, None).await;
    assert!(list.as_array().unwrap().is_empty());
    let (status, _) = call(&ctx, "POST", &format!("{base}/{id}/upload"), &odin, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &ctx,
        "POST",
        &format!("{base}/{id}/fail"),
        &odin,
        Some(json!({ "reason": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn o_aparelho_conta_o_que_deu_errado_e_o_silencio_vence() {
    let ctx = setup().await;
    let (ana, _) = in_room(&ctx).await;
    let (device, odin) = paired_device(&ctx).await;
    let body = json!({ "streamer_id": ctx.owner.id, "device_id": device, "seconds": 30 });

    let (_, clip) = call(&ctx, "POST", "/api/clips", &ana, Some(body.clone())).await;
    let id = clip["id"].as_str().unwrap().to_owned();
    let (status, failed) = call(
        &ctx,
        "POST",
        &format!("/api/stream-devices/self/clips/{id}/fail"),
        &odin,
        Some(json!({ "reason": "A transmissão acabou de começar." })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["reason"], "A transmissão acabou de começar.");

    // Sem resposta do aparelho, o motivo fala do Transmissor.
    let (_, clip) = call(&ctx, "POST", "/api/clips", &ana, Some(body)).await;
    let id = clip["id"].as_str().unwrap().to_owned();
    let expired = api::clips::expire(
        &ctx.db,
        Some(drafts(&ctx)),
        now() + api::clips::ANSWER_SECS + 1,
    )
    .await
    .unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].id, id);
    assert!(
        expired[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("Transmissor")
    );
}
