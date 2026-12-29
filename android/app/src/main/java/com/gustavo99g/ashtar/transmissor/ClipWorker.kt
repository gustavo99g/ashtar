package com.gustavo99g.ashtar.transmissor

import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/**
 * Os pedidos de clipe da tela do aparelho (ADR 0040), enquanto ele está no ar. O Transmissor não
 * tem o tempo real do app, então pergunta à API a cada [POLL_MS]. Cada pedido novo é cortado na
 * hora (o clipe é dos últimos segundos de quando foi pedido) e vai para a fila de envio, um de cada
 * vez e devagar, para não tomar a banda da transmissão: o mesmo caminho do app do PC.
 */
class ClipWorker(
    private val api: AshtarApi,
    /** `null`: o buffer não abriu; os pedidos voltam com o motivo. */
    private val recorder: ClipRecorder?,
    private val outDir: File,
) {
    private class Ready(val clip: PendingClip, val link: ClipUploadLink, val cut: ClipCut)

    private val seen = HashSet<String>()
    private val queue = Channel<Ready>(Channel.UNLIMITED)

    suspend fun run() = coroutineScope {
        // Sobras de uma transmissão que parou com clipes na fila.
        withContext(Dispatchers.IO) { outDir.deleteRecursively() }
        launch { for (ready in queue) send(ready) }
        while (isActive) {
            val pending = try {
                withContext(Dispatchers.IO) { api.pendingClips() }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                // Sem os clipes ligados na API, ou sem rede: pergunta de novo mais tarde.
                delay(IDLE_MS)
                continue
            }
            for (clip in pending) {
                if (seen.add(clip.id)) withContext(Dispatchers.IO) { prepare(clip) }
            }
            delay(POLL_MS)
        }
    }

    /** Corta e pede o link; o envio fica para a fila. */
    private suspend fun prepare(clip: PendingClip) {
        val out = File(outDir, "${clip.id}.mp4")
        try {
            val buffer = recorder ?: throw ClipException(NO_BUFFER)
            val cut = buffer.cut(clip.seconds, out)
            val link = api.clipUpload(clip.id)
            if (cut.file.length() > link.maxBytes) {
                out.delete()
                fail(clip, "O clipe ficou grande demais.")
                return
            }
            queue.send(Ready(clip, link, cut))
        } catch (error: CancellationException) {
            out.delete()
            throw error
        } catch (error: ClipException) {
            fail(clip, error.message ?: NO_BUFFER)
        } catch (error: ApiException) {
            // O pedido venceu ou foi cancelado do outro lado: nada a avisar.
            Log.w(TAG, "o clipe ${clip.id} não seguiu: ${error.message}")
            out.delete()
        } catch (error: Exception) {
            Log.w(TAG, "o clipe ${clip.id} falhou", error)
            out.delete()
            fail(clip, "Não deu para clipar a transmissão do aparelho.")
        }
    }

    private suspend fun send(ready: Ready) = withContext(Dispatchers.IO) {
        val (clip, link, cut) = Triple(ready.clip, ready.link, ready.cut)
        try {
            AshtarApi.putClip(link.url, cut.file)
            val cover = cut.cover?.let { jpeg ->
                runCatching { api.clipCover(clip.id, jpeg, cut.coverWidth, cut.coverHeight) }
                    .onFailure { Log.w(TAG, "o clipe ${clip.id} vai sem capa", it) }
                    .getOrNull()
            }
            api.clipReady(clip.id, cut.width, cut.height, cut.durationMs, cover)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Log.w(TAG, "o envio do clipe ${clip.id} falhou", error)
            fail(clip, error.message ?: "O envio do clipe parou no meio.")
        } finally {
            cut.file.delete()
        }
    }

    private fun fail(clip: PendingClip, reason: String) {
        runCatching { api.clipFail(clip.id, reason) }
            .onFailure { Log.w(TAG, "não deu para avisar a falha do clipe ${clip.id}", it) }
    }

    companion object {
        private const val TAG = "Clipes"
        private const val POLL_MS = 2_000L
        private const val IDLE_MS = 30_000L
        const val NO_BUFFER = "O aparelho não conseguiu abrir o codificador dos clipes."
    }
}
