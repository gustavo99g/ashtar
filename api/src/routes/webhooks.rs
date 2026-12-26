//! `POST /webhooks/livekit`: o LiveKit avisa quando alguém entra ou sai de uma
//! sala, ou liga e desliga a tela. A API relê a sala e manda a lista inteira
//! pelo WebSocket (`voice.participants`).
//!
//! Fora do `/api` e da `ClientPolicy`: quem chama é o LiveKit, não o app. A
//! assinatura (um JWT com o SHA-256 do corpo, feito com a chave da API do
//! LiveKit) é conferida antes de tudo.
//!
//! A sala de uma ligação privada (o nome é o id de uma conversa, ADR 0023)
//! nunca vira `voice.participants`: contaria a todos quem está falando com
//! quem. Nela, a saída de um dos dois (ou o fim da sala) encerra a ligação.

use axum::extract::State;
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use livekit_protocol::{DisconnectReason, ParticipantInfo, WebhookEvent};

use super::calls::announce_ended;
use crate::AppState;
use crate::calls;
use crate::chat::{access, dms};
use crate::db::now;
use crate::voice;

/// Os eventos que mudam a lista de quem está numa sala.
const ROOM_CHANGES: [&str; 5] = [
    "participant_joined",
    "participant_left",
    "participant_connection_aborted",
    "track_published",
    "track_unpublished",
];

/// O que fazer com um evento do LiveKit.
#[derive(Debug, PartialEq, Eq)]
pub enum RoomUpdate {
    /// Reler a sala e publicar a lista.
    Reread(String),
    /// A sala fechou: a lista é vazia, sem perguntar.
    Empty(String),
}

pub fn room_update(event: &WebhookEvent) -> Option<RoomUpdate> {
    let room = event.room.as_ref()?.name.clone();
    if event.event == "room_finished" {
        Some(RoomUpdate::Empty(room))
    } else if ROOM_CHANGES.contains(&event.event.as_str()) {
        Some(RoomUpdate::Reread(room))
    } else {
        None
    }
}

/// Os eventos que, numa sala de ligação, querem dizer que um dos dois saiu.
const LEAVES: [&str; 2] = ["participant_left", "participant_connection_aborted"];

/// Se quem saiu continua na sala por outra conexão: o app reconectou do zero, e o LiveKit derrubou a
/// conexão antiga da mesma pessoa. Não é uma saída.
fn replaced(participant: &ParticipantInfo) -> bool {
    participant.disconnect_reason() == DisconnectReason::DuplicateIdentity
}

/// Se o evento, numa sala de ligação privada, encerra a ligação: a sala fechou,
/// ou saiu a voz de alguém. A saída da tela (`:screen`) é só o fim da
/// transmissão.
pub fn ends_call(event: &WebhookEvent) -> bool {
    if event.event == "room_finished" {
        return true;
    }
    LEAVES.contains(&event.event.as_str())
        && event
            .participant
            .as_ref()
            .is_some_and(|p| !voice::is_screen_identity(&p.identity) && !replaced(p))
}

/// Quem saiu da sala pela voz, se o evento é essa saída. Os aparelhos de transmissão dele caem
/// junto (ADR 0038): o aparelho transmite para onde o dono está, e ele não está mais ali.
pub fn voice_left(event: &WebhookEvent) -> Option<(String, String)> {
    if !LEAVES.contains(&event.event.as_str()) {
        return None;
    }
    let room = event.room.as_ref()?.name.clone();
    let participant = event.participant.as_ref()?;
    let identity = &participant.identity;
    (!voice::is_screen_identity(identity) && !replaced(participant))
        .then(|| (room, identity.clone()))
}

/// Encerra a ligação da conversa `dm`, se o evento pede e ela está atendida.
async fn end_call(state: AppState, dm: dms::Dm) {
    match calls::end_by_room(&state.db, &dm, now()).await {
        Ok(Some(ended)) => announce_ended(&state, &ended),
        Ok(None) => {}
        Err(error) => eprintln!(
            "webhook: não deu para encerrar a ligação {}: {error}",
            dm.id
        ),
    }
}

pub async fn livekit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> StatusCode {
    let Some(receiver) = state.webhook.as_ref() else {
        // Sem `LIVEKIT_API_KEY`/`LIVEKIT_API_SECRET` não há como conferir.
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let auth = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let event = match receiver.receive(&body, auth) {
        Ok(event) => event,
        Err(error) => {
            eprintln!("webhook do livekit recusado: {error}");
            return StatusCode::UNAUTHORIZED;
        }
    };
    // A sala do Testar conexão: é só da pessoa, e ninguém a vê.
    if event
        .room
        .as_ref()
        .is_some_and(|room| room.name.starts_with(voice::TEST_ROOM_PREFIX))
    {
        return StatusCode::OK;
    }
    if let Some((room, user_id)) = voice_left(&event) {
        voice::drop_device_screens_in_background(room, user_id);
    }
    // A sala de uma ligação privada: nada sai para todos.
    if let Some(room) = event.room.as_ref() {
        match dms::get(&state.db, &room.name).await {
            Ok(Some(dm)) => {
                if ends_call(&event) {
                    end_call(state.clone(), dm).await;
                }
                return StatusCode::OK;
            }
            Ok(None) => {}
            Err(error) => {
                // Sem saber se é privada, não publica nada: o LiveKit tenta de novo.
                eprintln!("webhook: não deu para ler a sala {}: {error}", room.name);
                return StatusCode::INTERNAL_SERVER_ERROR;
            }
        }
    }
    match room_update(&event) {
        Some(RoomUpdate::Empty(room)) => {
            state.hub.start_voice_read(&room);
            match access::audience(&state.db, &room).await {
                Ok(to) => state.hub.publish_voice_participants(room, Vec::new(), to),
                Err(error) => {
                    eprintln!("webhook: não deu para ler quem acessa a sala {room}: {error}");
                    return StatusCode::INTERNAL_SERVER_ERROR;
                }
            }
        }
        // Relê à parte: o LiveKit espera a resposta, e a consulta leva até 5 s.
        Some(RoomUpdate::Reread(room)) => {
            tokio::spawn(reread(state.clone(), room));
        }
        None => {}
    }
    StatusCode::OK
}

/// Pergunta ao LiveKit quem está na sala e publica, a não ser que uma releitura
/// mais nova da mesma sala tenha sido pedida enquanto esta esperava.
pub(crate) async fn reread(state: AppState, room: String) {
    let n = state.hub.start_voice_read(&room);
    let participants = match voice::list_room(&room).await {
        Ok(listed) => voice::join_participants(&state.db, listed).await,
        Err(error) => Err(error),
    };
    let read = match participants {
        Ok(participants) => access::audience(&state.db, &room)
            .await
            .map(|to| (participants, to)),
        Err(error) => Err(error),
    };
    match read {
        Ok((participants, to)) if state.hub.is_latest_voice_read(&room, n) => {
            state.hub.publish_voice_participants(room, participants, to);
        }
        Ok(_) => {}
        Err(error) => eprintln!("livekit: não deu para reler a sala {room}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit_protocol::Room;

    fn event(name: &str, room: Option<&str>) -> WebhookEvent {
        WebhookEvent {
            event: name.into(),
            room: room.map(|name| Room {
                name: name.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn so_o_que_muda_a_lista_rele_a_sala() {
        assert_eq!(
            room_update(&event("participant_joined", Some("sala"))),
            Some(RoomUpdate::Reread("sala".into()))
        );
        assert_eq!(
            room_update(&event("track_unpublished", Some("sala"))),
            Some(RoomUpdate::Reread("sala".into()))
        );
        assert_eq!(
            room_update(&event("room_finished", Some("sala"))),
            Some(RoomUpdate::Empty("sala".into()))
        );
        assert_eq!(room_update(&event("room_started", Some("sala"))), None);
        assert_eq!(room_update(&event("egress_ended", Some("sala"))), None);
        assert_eq!(room_update(&event("participant_joined", None)), None);
    }

    fn with_participant(name: &str, identity: &str) -> WebhookEvent {
        WebhookEvent {
            participant: Some(ParticipantInfo {
                identity: identity.into(),
                ..Default::default()
            }),
            ..event(name, Some("conversa"))
        }
    }

    #[test]
    fn a_ligacao_acaba_quando_sai_a_voz_de_um_dos_dois() {
        assert!(ends_call(&with_participant("participant_left", "kid")));
        assert!(ends_call(&with_participant(
            "participant_connection_aborted",
            "kid"
        )));
        assert!(ends_call(&event("room_finished", Some("conversa"))));
        // A tela que para não derruba a ligação.
        assert!(!ends_call(&with_participant(
            "participant_left",
            "kid:screen"
        )));
        assert!(!ends_call(&with_participant("participant_joined", "kid")));
        assert!(!ends_call(&with_participant("track_unpublished", "kid")));
    }

    #[test]
    fn reconectar_do_zero_nao_e_sair() {
        let mut event = with_participant("participant_left", "kid");
        if let Some(participant) = event.participant.as_mut() {
            participant.set_disconnect_reason(DisconnectReason::DuplicateIdentity);
        }
        assert!(!ends_call(&event));
        assert!(voice_left(&event).is_none());
    }

    #[test]
    fn a_saida_da_voz_derruba_os_aparelhos_e_a_da_tela_nao() {
        let left = voice_left(&with_participant("participant_left", "kid"));
        assert_eq!(left.map(|(_, who)| who).as_deref(), Some("kid"));
        assert!(voice_left(&with_participant("participant_connection_aborted", "kid")).is_some());
        assert!(voice_left(&with_participant("participant_left", "kid:screen")).is_none());
        assert!(voice_left(&with_participant("participant_left", "kid:screen-odin")).is_none());
        assert!(voice_left(&with_participant("participant_joined", "kid")).is_none());
        // A tela de um aparelho que cai também não encerra a ligação.
        assert!(!ends_call(&with_participant(
            "participant_left",
            "kid:screen-odin"
        )));
    }
}
