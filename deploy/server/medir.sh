#!/usr/bin/env bash
# Mede a VPS durante uma noite de uso: CPU, memória e rede da máquina, CPU e memória do LiveKit e da
# API, e, pelas métricas do LiveKit, quantas pessoas, transmissões e quem assiste. Serve para saber
# até quantas pessoas assistindo a VPS aguenta (plano da v1.0, Etapa 8).
#
#   ./medir.sh [intervalo]        mede a cada `intervalo` segundos (padrão 15) até o Ctrl+C,
#                                 grava em data/medicoes/<data>_<hora>.csv e mostra o resumo no fim
#   ./medir.sh resumo <arquivo>   mostra de novo o resumo de uma medição
#
# Rode dentro do tmux (ou com nohup), para a medição não cair junto com o SSH:
#   tmux new -s medir './medir.sh'   (sair sem parar: Ctrl+B e D; voltar: tmux attach -t medir)
#
# As pessoas e as transmissões vêm das métricas do LiveKit, ligadas no livekit.yaml.template
# (`prometheus.port`, só no 127.0.0.1). Sem elas, essas colunas ficam vazias e o resto funciona.
# Não muda nada no servidor: só lê.
set -euo pipefail

cd "$(dirname "$0")"

METRICS_URL="${METRICS_URL:-http://127.0.0.1:6789/metrics}"

# ---------------------------------------------------------------------------------------------
# Resumo: média e pico de cada coluna, e a hora do pico das colunas que mais importam.

resumo() {
  local file="$1"
  if [[ ! -f "$file" ]]; then
    echo "Não achei $file" >&2
    exit 1
  fi
  awk -F, '
    NR == 1 { for (i = 1; i <= NF; i++) name[i] = $i; cols = NF; next }
    {
      rows++
      if (rows == 1) first = $1
      last = $1
      for (i = 2; i <= cols; i++) {
        if ($i == "") continue
        n[i]++; sum[i] += $i
        if (!(i in max) || $i + 0 > max[i] + 0) { max[i] = $i; at[i] = $1 }
      }
    }
    END {
      if (rows == 0) { print "A medição está vazia."; exit }
      printf "Medição de %s a %s (%d amostras)\n\n", first, last, rows
      printf "%-26s %10s %10s   %s\n", "", "média", "pico", "hora do pico"
      for (i = 2; i <= cols; i++) {
        if (n[i] == 0) { printf "%-26s %10s %10s\n", name[i], "-", "-"; continue }
        printf "%-26s %10.1f %10.1f   %s\n", name[i], sum[i] / n[i], max[i], at[i]
      }
    }
  ' "$file"
}

if [[ "${1:-}" == "resumo" ]]; then
  resumo "${2:?uso: ./medir.sh resumo <arquivo.csv>}"
  exit 0
fi

INTERVAL="${1:-15}"
if ! [[ "$INTERVAL" =~ ^[0-9]+$ ]] || (( INTERVAL < 5 )); then
  echo "O intervalo é em segundos, 5 ou mais." >&2
  exit 1
fi

# ---------------------------------------------------------------------------------------------
# Leituras. Cada uma devolve números já prontos para o CSV.

# CPU da máquina: os contadores de /proc/stat (total e ocioso), para a diferença entre amostras.
cpu_counters() {
  awk '/^cpu / { idle = $5 + $6; total = 0; for (i = 2; i <= NF; i++) total += $i; print total, idle }' /proc/stat
}

# Memória usada da máquina, em MB (o que não está disponível).
mem_used_mb() {
  awk '/^MemTotal:/ { t = $2 } /^MemAvailable:/ { a = $2 } END { printf "%.0f", (t - a) / 1024 }' /proc/meminfo
}

# Bytes recebidos e enviados pela placa de rede da rota padrão.
IFACE="$(ip route show default 2>/dev/null | awk '{ for (i = 1; i < NF; i++) if ($i == "dev") { print $(i + 1); exit } }' || true)"
net_bytes() {
  awk -v iface="$IFACE:" '$1 == iface { print $2, $10 }' /proc/net/dev
}

# CPU (%) e memória (MB) de um serviço do compose, pelo `docker stats`.
container_stats() {
  local id
  id="$(docker compose ps -q "$1" 2>/dev/null | head -n1 || true)"
  if [[ -z "$id" ]]; then
    echo ","
    return
  fi
  docker stats --no-stream --format '{{.CPUPerc}} {{.MemUsage}}' "$id" 2>/dev/null | awk '
    {
      cpu = $1; sub("%", "", cpu)
      mem = $2; value = mem + 0; unit = mem; gsub(/[0-9.]/, "", unit)
      if (unit == "GiB" || unit == "GB") value *= 1024
      else if (unit == "KiB" || unit == "kB") value /= 1024
      else if (unit == "B") value /= 1048576
      printf "%s,%.0f", cpu, value
    }
  ' || echo ","
}

# As métricas do LiveKit que interessam, numa linha: salas, pessoas conectadas (cada tela
# transmitida é uma conexão a mais), faixas de áudio e vídeo publicadas, assinaturas de áudio e
# vídeo (uma assinatura de vídeo é uma pessoa assistindo uma tela ou câmera) e os bytes de mídia
# que entraram e saíram do LiveKit desde que ele subiu.
livekit_metrics() {
  local text
  if ! text="$(curl -fsS --max-time 3 "$METRICS_URL" 2>/dev/null)"; then
    echo ",,,,,,,,"
    return
  fi
  printf '%s\n' "$text" | awk '
    /^#/ { next }
    {
      metric = $1; value = $NF
      split(metric, part, "{"); base = part[1]
      if (base == "livekit_room_total") rooms += value
      else if (base == "livekit_participant_total") people += value
      else if (base == "livekit_track_published_total") {
        if (metric ~ /kind="AUDIO"/) pub_audio += value
        else if (metric ~ /kind="VIDEO"/) pub_video += value
      }
      else if (base == "livekit_track_subscribed_total") {
        if (metric ~ /kind="AUDIO"/) sub_audio += value
        else if (metric ~ /kind="VIDEO"/) sub_video += value
      }
      else if (base == "livekit_packet_bytes") {
        if (metric ~ /direction="incoming"/) bytes_in += value
        else if (metric ~ /direction="outgoing"/) bytes_out += value
      }
    }
    END {
      printf "%d,%d,%d,%d,%d,%d,%.0f,%.0f,ok", rooms, people, pub_audio, pub_video, sub_audio, sub_video, bytes_in, bytes_out
    }
  '
}

# Mbps entre duas leituras de bytes, separadas por `seconds`.
mbps() {
  awk -v a="$1" -v b="$2" -v s="$3" 'BEGIN { if (a == "" || b == "" || s <= 0 || b < a) print ""; else printf "%.2f", (b - a) * 8 / s / 1000000 }'
}

# ---------------------------------------------------------------------------------------------
# A medição.

mkdir -p data/medicoes
file="data/medicoes/$(date +%Y-%m-%d_%H%M).csv"
echo "hora,cpu_vps_pct,mem_vps_mb,rede_entrada_mbps,rede_saida_mbps,cpu_livekit_pct,mem_livekit_mb,cpu_api_pct,mem_api_mb,salas,pessoas,faixas_audio,faixas_video,assinaturas_audio,assinaturas_video,livekit_entrada_mbps,livekit_saida_mbps" > "$file"

if [[ -z "$IFACE" ]]; then
  echo "Aviso: não achei a placa de rede da rota padrão; as colunas de rede ficam vazias." >&2
fi
if [[ "$(livekit_metrics)" != *ok ]]; then
  echo "Aviso: as métricas do LiveKit não responderam em $METRICS_URL; pessoas e transmissões ficam vazias." >&2
  echo "       Veja \"Medir uma noite cheia\" no README para ligar." >&2
fi

finish() {
  echo
  echo "Medição gravada em $file"
  echo
  resumo "$file"
  exit 0
}
trap finish INT TERM

echo "Medindo a cada ${INTERVAL} s em $file. Ctrl+C para parar e ver o resumo."

read -r cpu_total cpu_idle < <(cpu_counters) || true
read -r net_in net_out < <(net_bytes || echo " ") || true
IFS=, read -r _ _ _ _ _ _ lk_in lk_out _ < <(livekit_metrics) || true
then_s="$(date +%s)"

while true; do
  sleep "$INTERVAL" &
  wait $! || true

  now_s="$(date +%s)"
  elapsed=$(( now_s - then_s ))
  then_s="$now_s"

  read -r new_total new_idle < <(cpu_counters) || true
  cpu_pct="$(awk -v t=$(( new_total - cpu_total )) -v i=$(( new_idle - cpu_idle )) 'BEGIN { if (t > 0) printf "%.1f", (t - i) * 100 / t }')"
  cpu_total="$new_total"; cpu_idle="$new_idle"

  read -r new_in new_out < <(net_bytes || echo " ") || true
  rx="$(mbps "${net_in:-}" "${new_in:-}" "$elapsed")"
  tx="$(mbps "${net_out:-}" "${new_out:-}" "$elapsed")"
  net_in="${new_in:-}"; net_out="${new_out:-}"

  IFS=, read -r rooms people pub_a pub_v sub_a sub_v new_lk_in new_lk_out _ < <(livekit_metrics) || true
  lk_rx="$(mbps "${lk_in:-}" "${new_lk_in:-}" "$elapsed")"
  lk_tx="$(mbps "${lk_out:-}" "${new_lk_out:-}" "$elapsed")"
  lk_in="${new_lk_in:-}"; lk_out="${new_lk_out:-}"

  line="$(date +%H:%M:%S),$cpu_pct,$(mem_used_mb),$rx,$tx,$(container_stats livekit),$(container_stats api),$rooms,$people,$pub_a,$pub_v,$sub_a,$sub_v,$lk_rx,$lk_tx"
  echo "$line" >> "$file"
  printf '%s  cpu %s%%  saída %s Mbps  pessoas %s  assistindo %s\n' \
    "${line%%,*}" "${cpu_pct:--}" "${tx:--}" "${people:--}" "${sub_v:--}"
done
