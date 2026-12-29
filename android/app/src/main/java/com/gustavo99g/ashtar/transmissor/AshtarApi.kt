package com.gustavo99g.ashtar.transmissor

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/** Uma recusa da API (`{ kind, message }`) ou a falta de resposta, com o texto pronto para mostrar. */
class ApiException(val status: Int, val kind: String, message: String) : Exception(message)

/** Para onde a tela vai: a sala de voz ou a ligação em que o dono está. */
data class Target(val channelId: String, val kind: String, val name: String) {
    /** "na sala geral" ou "na ligação com juju". */
    val label: String
        get() = if (kind == "call") "na ligação com $name" else "na sala $name"
}

data class Paired(val token: String, val ownerName: String, val deviceName: String)

data class SelfInfo(val ownerName: String, val deviceName: String, val target: Target?)

data class ScreenToken(val token: String, val url: String, val target: Target)

/** Um pedido de clipe da tela deste aparelho (ADR 0040). */
data class PendingClip(val id: String, val seconds: Int)

/** Para onde vai o MP4 do clipe: o R2 (ou a pasta da API, em desenvolvimento). */
data class ClipUploadLink(val url: String, val maxBytes: Long)

/**
 * As rotas do aparelho de transmissão (ADR 0038), em `HttpURLConnection` puro. Bloqueia: chame de
 * fora da thread principal.
 */
class AshtarApi(baseUrl: String, private val token: String? = null) {
    private val base = normalizeBaseUrl(baseUrl)

    fun pair(code: String, name: String): Paired {
        val body = JSONObject().put("code", code.trim()).put("name", name)
        val json = request("POST", "/api/stream-devices/pair", body)
        return Paired(
            token = json.getString("token"),
            ownerName = shownName(json.getJSONObject("owner")),
            deviceName = json.getJSONObject("device").getString("name"),
        )
    }

    fun self(): SelfInfo {
        val json = request("GET", "/api/stream-devices/self", null)
        return SelfInfo(
            ownerName = shownName(json.getJSONObject("owner")),
            deviceName = json.getJSONObject("device").getString("name"),
            target = json.optJSONObject("target")?.let(::target),
        )
    }

    fun screenToken(): ScreenToken {
        val json = request("POST", "/api/stream-devices/self/screen-token", null)
        return ScreenToken(
            token = json.getString("token"),
            url = json.getString("url"),
            target = target(json.getJSONObject("target")),
        )
    }

    /** Os pedidos de clipe que esperam este aparelho. */
    fun pendingClips(): List<PendingClip> = parsePendingClips(requestText("GET", "/api/stream-devices/self/clips", null, null))

    /** O link de envio do clipe `id`; o clipe passa a "enviando". */
    fun clipUpload(id: String): ClipUploadLink {
        val json = request("POST", "/api/stream-devices/self/clips/$id/upload", null)
        return ClipUploadLink(json.getString("url"), json.optLong("max_bytes", 250L * 1024 * 1024))
    }

    /** Manda a capa (JPEG) do clipe; devolve o id do arquivo, para o [clipReady]. */
    fun clipCover(id: String, jpeg: ByteArray, width: Int, height: Int): String {
        val path = "/api/stream-devices/self/clips/$id/cover?width=$width&height=$height"
        val json = JSONObject(requestText("POST", path, jpeg, "image/jpeg").ifBlank { "{}" })
        return json.getString("id")
    }

    /** O MP4 chegou: a mensagem vai para o #clipes, em nome de quem clipou. */
    fun clipReady(id: String, width: Int, height: Int, durationMs: Long, thumbnail: String?) {
        val body = JSONObject()
            .put("width", width)
            .put("height", height)
            .put("duration_ms", durationMs)
        thumbnail?.let { body.put("thumbnail", it) }
        request("POST", "/api/stream-devices/self/clips/$id/ready", body)
    }

    /** Não deu: quem clipou recebe o motivo. */
    fun clipFail(id: String, reason: String) {
        request("POST", "/api/stream-devices/self/clips/$id/fail", JSONObject().put("reason", reason.take(200)))
    }

    private fun request(method: String, path: String, body: JSONObject?): JSONObject {
        val text = requestText(method, path, body?.toString()?.toByteArray(), body?.let { "application/json" })
        return if (text.isBlank()) JSONObject() else JSONObject(text)
    }

    private fun requestText(method: String, path: String, body: ByteArray?, contentType: String?): String {
        val connection = try {
            (URL(base + path).openConnection() as HttpURLConnection).apply {
                requestMethod = method
                connectTimeout = TIMEOUT_MS
                readTimeout = TIMEOUT_MS
                setRequestProperty("Accept", "application/json")
                setRequestProperty("X-Stream-Device-Version", BuildConfig.VERSION_NAME)
                token?.let { setRequestProperty("Authorization", "Bearer $it") }
                if (body != null) {
                    doOutput = true
                    setRequestProperty("Content-Type", contentType ?: "application/octet-stream")
                    setFixedLengthStreamingMode(body.size)
                    outputStream.use { it.write(body) }
                }
            }
        } catch (error: IOException) {
            throw offline()
        } catch (error: IllegalArgumentException) {
            throw ApiException(0, "invalid_url", "Esse endereço do servidor não é válido.")
        }
        try {
            val status = try {
                connection.responseCode
            } catch (error: IOException) {
                throw offline()
            }
            val stream = if (status in 200..299) connection.inputStream else connection.errorStream
            val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
            if (status in 200..299) return text
            throw refusal(status, text)
        } finally {
            connection.disconnect()
        }
    }

    companion object {
        private const val TIMEOUT_MS = 10_000
        /** O envio do clipe não toma a banda da transmissão: 2 MB/s, como o PC. */
        const val CLIP_UPLOAD_RATE = 2L * 1024 * 1024

        /** A lista do `GET self/clips`. */
        fun parsePendingClips(text: String): List<PendingClip> {
            if (text.isBlank()) return emptyList()
            val array = JSONArray(text)
            return (0 until array.length()).map { i ->
                val clip = array.getJSONObject(i)
                PendingClip(clip.getString("id"), clip.getInt("seconds"))
            }
        }

        /**
         * O `PUT` do MP4 no link do [clipUpload], sem a sessão do aparelho (o link já leva a
         * assinatura), a no máximo [rate] bytes por segundo. Bloqueia.
         */
        fun putClip(url: String, file: File, rate: Long = CLIP_UPLOAD_RATE) {
            val size = file.length()
            val connection = try {
                (URL(url).openConnection() as HttpURLConnection).apply {
                    requestMethod = "PUT"
                    connectTimeout = TIMEOUT_MS
                    readTimeout = 60_000
                    doOutput = true
                    setRequestProperty("Content-Type", "video/mp4")
                    setFixedLengthStreamingMode(size)
                }
            } catch (error: IOException) {
                throw offline()
            }
            try {
                val started = System.nanoTime()
                var sent = 0L
                connection.outputStream.use { out ->
                    file.inputStream().use { input ->
                        val chunk = ByteArray(64 * 1024)
                        while (true) {
                            val read = input.read(chunk)
                            if (read < 0) break
                            out.write(chunk, 0, read)
                            sent += read
                            val aheadMs = sent * 1000 / rate - (System.nanoTime() - started) / 1_000_000
                            if (aheadMs > 0) Thread.sleep(aheadMs)
                        }
                    }
                }
                val status = connection.responseCode
                if (status !in 200..299) {
                    throw ApiException(status, "upload", "O servidor recusou o clipe ($status).")
                }
            } catch (error: IOException) {
                throw ApiException(0, "network", "O envio do clipe parou no meio.")
            } finally {
                connection.disconnect()
            }
        }

        /** Sem `/` no fim, e com `https://` quando a pessoa digitou só o domínio. */
        fun normalizeBaseUrl(input: String): String {
            val trimmed = input.trim().trimEnd('/')
            if (trimmed.isEmpty()) return trimmed
            return if (trimmed.startsWith("http://") || trimmed.startsWith("https://")) trimmed else "https://$trimmed"
        }

        /** O corpo de erro da API, ou um texto pelo status quando não veio um. */
        fun refusal(status: Int, text: String): ApiException {
            val parsed = runCatching { JSONObject(text) }.getOrNull()
            val kind = parsed?.optString("kind").orEmpty().ifEmpty { "http" }
            val message = parsed?.optString("message").orEmpty().ifEmpty {
                when (status) {
                    401 -> "Este aparelho não está mais pareado. Pareie de novo."
                    else -> "O servidor recusou o pedido ($status)."
                }
            }
            return ApiException(status, kind, message)
        }

        private fun offline() = ApiException(
            0,
            "network",
            "Não foi possível falar com o servidor. Confira a internet e o endereço.",
        )

        private fun shownName(user: JSONObject): String =
            user.optString("display_name").takeIf { it.isNotBlank() && it != "null" } ?: user.getString("nick")

        private fun target(json: JSONObject) = Target(
            channelId = json.getString("channel_id"),
            kind = json.getString("kind"),
            name = json.getString("name"),
        )
    }
}
