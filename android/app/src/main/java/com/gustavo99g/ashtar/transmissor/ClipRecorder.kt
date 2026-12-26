package com.gustavo99g.ashtar.transmissor

import android.graphics.Bitmap
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.media.MediaMuxer
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import livekit.org.webrtc.EglBase
import livekit.org.webrtc.EglRenderer
import livekit.org.webrtc.GlRectDrawer
import livekit.org.webrtc.VideoFrame
import livekit.org.webrtc.VideoSink
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/** Um clipe que não deu: o texto vai para quem clipou. */
class ClipException(message: String) : Exception(message)

/** O MP4 cortado, com as medidas que a API pede. */
data class ClipCut(
    val file: File,
    val width: Int,
    val height: Int,
    val durationMs: Long,
    /** A capa em JPEG, com o tamanho dela. */
    val cover: ByteArray?,
    val coverWidth: Int,
    val coverHeight: Int,
)

/**
 * O buffer dos clipes do Transmissor (ADR 0040): o PC guarda o H.264 que já manda, mas a LiveKit do
 * Android codifica por dentro e não entrega os bytes. Aqui os quadros da tela vão também para um
 * segundo codificador H.264 do aparelho (pelo GL, sem passar pela CPU), na mesma resolução e no
 * mesmo bitrate da transmissão, e o áudio do jogo para um AAC. Os últimos 2 minutos ficam no disco
 * ([VideoBuffer]); um pedido corta os últimos segundos num MP4 ([cut]).
 *
 * Nada aqui pode derrubar a transmissão: se o codificador não abrir, os clipes ficam sem buffer e
 * o pedido volta com o motivo.
 */
class ClipRecorder(
    private val cacheDir: File,
    private val eglContext: EglBase.Context,
    private val bitrateBps: Int,
    private val fps: Int,
) {
    private val video = VideoBuffer(File(cacheDir, "clipes"))
    private val audio = AudioBuffer()
    private val thread = HandlerThread("clipes-video").apply { start() }
    private val handler = Handler(thread.looper)

    private val lock = Any()
    private var renderer: EglRenderer? = null
    private var codec: MediaCodec? = null
    private var width = 0
    private var height = 0
    @Volatile private var videoFormat: MediaFormat? = null
    @Volatile private var broken: String? = null
    @Volatile private var released = false

    private val audioEncoder = AudioEncoder(audio)

    /** Recebe os quadros da tela (o mesmo `addRenderer` do contador de quadros). */
    val sink = VideoSink { frame -> onFrame(frame) }

    private fun onFrame(frame: VideoFrame) {
        if (released || broken != null) return
        val w = frame.rotatedWidth and 1.inv()
        val h = frame.rotatedHeight and 1.inv()
        if (w <= 0 || h <= 0) return
        val target = synchronized(lock) {
            // O fim pode ter passado entre a conferência de cima e aqui: não reabre o codificador.
            if (released) return
            if (w != width || h != height) {
                stopVideo()
                // O que estava guardado tem outro tamanho: não dá para juntar no mesmo clipe.
                video.clear()
                if (!startVideo(w, h)) return
            }
            renderer
        } ?: return
        // O carimbo do relógio do aparelho, o mesmo do áudio: o da captura pode ter outra base.
        target.onFrame(VideoFrame(frame.buffer, frame.rotation, System.nanoTime()))
    }

    private fun startVideo(w: Int, h: Int): Boolean {
        return try {
            val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h).apply {
                setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps)
                setInteger(MediaFormat.KEY_FRAME_RATE, fps)
                setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, GOP_SECONDS)
            }
            val encoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            encoder.setCallback(VideoCallback(), handler)
            encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            val surface = encoder.createInputSurface()
            encoder.start()
            val eglRenderer = EglRenderer("clipes")
            eglRenderer.init(eglContext, EglBase.CONFIG_RECORDABLE, GlRectDrawer(), true)
            eglRenderer.createEglSurface(surface)
            codec = encoder
            renderer = eglRenderer
            width = w
            height = h
            videoFormat = null
            true
        } catch (error: Exception) {
            Log.w(TAG, "o codificador dos clipes não abriu", error)
            broken = "O aparelho não conseguiu abrir o codificador dos clipes."
            stopVideo()
            false
        }
    }

    private fun stopVideo() {
        renderer?.let { runCatching { it.release() } }
        renderer = null
        codec?.let {
            runCatching { it.stop() }
            runCatching { it.release() }
        }
        codec = null
        width = 0
        height = 0
    }

    private inner class VideoCallback : MediaCodec.Callback() {
        private var scratch = ByteArray(256 * 1024)

        override fun onInputBufferAvailable(codec: MediaCodec, index: Int) = Unit

        override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
            try {
                val config = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
                if (!config && info.size > 0 && !released) {
                    val buffer = codec.getOutputBuffer(index)
                    if (buffer != null) {
                        if (scratch.size < info.size) scratch = ByteArray(info.size * 2)
                        buffer.position(info.offset)
                        buffer.get(scratch, 0, info.size)
                        val key = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
                        video.add(scratch, info.size, info.presentationTimeUs, key)
                    }
                }
                codec.releaseOutputBuffer(index, false)
            } catch (error: Exception) {
                // O codificador já parou (troca de tamanho, fim da transmissão).
                Log.d(TAG, "quadro dos clipes perdido", error)
            }
        }

        override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) {
            videoFormat = format
        }

        override fun onError(codec: MediaCodec, error: MediaCodec.CodecException) {
            Log.w(TAG, "o codificador dos clipes falhou", error)
            broken = "O codificador dos clipes do aparelho parou."
        }
    }

    /** O áudio do jogo, como sai para a sala (depois da mistura do [GameAudio]). */
    fun onAudio(buffer: ByteBuffer, bytes: Int, audioFormat: Int, channels: Int, sampleRate: Int) {
        if (released) return
        audioEncoder.offer(buffer, bytes, audioFormat, channels, sampleRate)
    }

    /**
     * Corta os últimos [seconds] segundos em [out]. Rápido (só copia o que já está codificado);
     * chame fora da thread principal.
     */
    fun cut(seconds: Int, out: File): ClipCut {
        broken?.let { throw ClipException(it) }
        val format = videoFormat ?: throw ClipException(NOTHING_YET)
        val selection = video.select(seconds) ?: throw ClipException(NOTHING_YET)
        try {
            if (selection.endUs - selection.startUs < MIN_US) throw ClipException(NOTHING_YET)
            val sounds = audio.between(selection.startUs, selection.endUs + FRAME_SLACK_US)
            val audioFormat = audioEncoder.format
            out.parentFile?.mkdirs()
            out.delete()
            val muxer = MediaMuxer(out.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            try {
                val videoTrack = muxer.addTrack(format)
                val audioTrack = if (audioFormat != null && sounds.isNotEmpty()) muxer.addTrack(audioFormat) else -1
                muxer.start()
                val info = MediaCodec.BufferInfo()
                var bytes = ByteArray(512 * 1024)
                var next = 0
                for (sample in selection.samples) {
                    // O áudio que vem antes deste quadro, na ordem, para o MP4 sair intercalado.
                    if (audioTrack >= 0) {
                        while (next < sounds.size && sounds[next].ptsUs <= sample.ptsUs) {
                            writeAudio(muxer, audioTrack, sounds[next], selection.startUs, info)
                            next++
                        }
                    }
                    if (bytes.size < sample.size) bytes = ByteArray(sample.size * 2)
                    val size = video.read(selection, sample, bytes)
                    val flags = if (sample.key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                    info.set(0, size, sample.ptsUs - selection.startUs, flags)
                    muxer.writeSampleData(videoTrack, ByteBuffer.wrap(bytes, 0, size), info)
                }
                if (audioTrack >= 0) {
                    while (next < sounds.size) {
                        writeAudio(muxer, audioTrack, sounds[next], selection.startUs, info)
                        next++
                    }
                }
                muxer.stop()
            } finally {
                runCatching { muxer.release() }
            }
            val durationUs = selection.endUs - selection.startUs + 1_000_000L / fps.coerceAtLeast(1)
            val (jpeg, coverWidth, coverHeight) = coverOf(out, durationUs)
            return ClipCut(
                file = out,
                width = videoWidth(format),
                height = videoHeight(format),
                durationMs = durationUs / 1000,
                cover = jpeg,
                coverWidth = coverWidth,
                coverHeight = coverHeight,
            )
        } catch (error: ClipException) {
            out.delete()
            throw error
        } catch (error: Exception) {
            Log.w(TAG, "o corte do clipe falhou", error)
            out.delete()
            throw ClipException("Não deu para cortar o clipe no aparelho.")
        } finally {
            video.release(selection)
        }
    }

    private fun writeAudio(
        muxer: MediaMuxer,
        track: Int,
        sample: AudioBuffer.Sample,
        startUs: Long,
        info: MediaCodec.BufferInfo,
    ) {
        info.set(0, sample.data.size, sample.ptsUs - startUs, MediaCodec.BUFFER_FLAG_KEY_FRAME)
        muxer.writeSampleData(track, ByteBuffer.wrap(sample.data), info)
    }

    /** O último quadro-chave do clipe, com até 640 de largura, em JPEG. */
    private fun coverOf(file: File, durationUs: Long): Triple<ByteArray?, Int, Int> {
        val retriever = MediaMetadataRetriever()
        return try {
            retriever.setDataSource(file.path)
            val frame = retriever.getFrameAtTime(durationUs, MediaMetadataRetriever.OPTION_PREVIOUS_SYNC)
                ?: return Triple(null, 0, 0)
            val scale = minOf(1f, COVER_WIDTH.toFloat() / frame.width)
            val w = (frame.width * scale).toInt().coerceAtLeast(1)
            val h = (frame.height * scale).toInt().coerceAtLeast(1)
            val small = if (scale < 1f) Bitmap.createScaledBitmap(frame, w, h, true) else frame
            val out = ByteArrayOutputStream()
            small.compress(Bitmap.CompressFormat.JPEG, 80, out)
            if (small !== frame) small.recycle()
            frame.recycle()
            Triple(out.toByteArray(), w, h)
        } catch (error: Exception) {
            Log.w(TAG, "sem a capa do clipe", error)
            Triple(null, 0, 0)
        } finally {
            runCatching { retriever.release() }
        }
    }

    private fun videoWidth(format: MediaFormat): Int =
        if (format.containsKey(MediaFormat.KEY_WIDTH)) format.getInteger(MediaFormat.KEY_WIDTH) else width

    private fun videoHeight(format: MediaFormat): Int =
        if (format.containsKey(MediaFormat.KEY_HEIGHT)) format.getInteger(MediaFormat.KEY_HEIGHT) else height

    /** Para tudo e apaga o buffer. */
    fun release() {
        released = true
        synchronized(lock) { stopVideo() }
        audioEncoder.release()
        handler.post {
            video.clear()
            audio.clear()
        }
        thread.quitSafely()
    }

    companion object {
        private const val TAG = "Clipes"
        /** Um quadro-chave a cada 2 s: o clipe começa no máximo 2 s antes do pedido. */
        private const val GOP_SECONDS = 2
        /** Menos que isso guardado não vira clipe. */
        private const val MIN_US = 1_000_000L
        private const val FRAME_SLACK_US = 50_000L
        private const val COVER_WIDTH = 640
        const val NOTHING_YET = "A transmissão do aparelho acabou de começar: ainda não tem o que clipar."
    }
}

/**
 * O AAC do áudio do jogo, numa thread própria (o callback do áudio não pode esperar). Recebe o PCM
 * em 16 bits ou em float, e guarda os pedaços codificados no [AudioBuffer].
 */
private class AudioEncoder(private val buffer: AudioBuffer) {
    private class Pcm(val data: ByteArray, val ptsUs: Long, val channels: Int, val sampleRate: Int)

    private val queue = LinkedBlockingQueue<Pcm>(QUEUE)
    @Volatile private var running = true
    @Volatile var format: MediaFormat? = null
        private set
    private var codec: MediaCodec? = null
    private var channels = 0
    private var sampleRate = 0
    private val thread = Thread({ loop() }, "clipes-audio").apply { start() }

    fun offer(source: ByteBuffer, bytes: Int, audioFormat: Int, channels: Int, sampleRate: Int) {
        if (!running || bytes <= 0 || channels <= 0 || sampleRate <= 0) return
        val now = System.nanoTime() / 1000
        val data = when (audioFormat) {
            AudioFormat.ENCODING_PCM_FLOAT -> {
                val floats = source.duplicate().order(ByteOrder.nativeOrder())
                floats.position(0)
                val count = minOf(bytes, floats.remaining()) / 4
                val out = ByteBuffer.allocate(count * 2).order(ByteOrder.LITTLE_ENDIAN)
                repeat(count) {
                    val v = floats.float.coerceIn(-1f, 1f)
                    out.putShort((v * Short.MAX_VALUE).toInt().toShort())
                }
                out.array()
            }
            AudioFormat.ENCODING_PCM_16BIT -> {
                val copy = ByteArray(minOf(bytes, source.capacity()))
                val dup = source.duplicate()
                dup.position(0)
                dup.get(copy)
                copy
            }
            else -> return
        }
        // O carimbo é o do começo do pedaço: o fim é agora.
        val durationUs = data.size / 2L / channels * 1_000_000L / sampleRate
        queue.offer(Pcm(data, now - durationUs, channels, sampleRate))
    }

    private fun loop() {
        val info = MediaCodec.BufferInfo()
        while (running) {
            val pcm = try {
                queue.poll(20, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                break
            }
            try {
                if (pcm != null) feed(pcm)
                drain(info)
            } catch (error: Exception) {
                Log.w("Clipes", "o AAC dos clipes falhou; os clipes saem sem som", error)
                stop()
                running = false
            }
        }
        stop()
    }

    private fun feed(pcm: Pcm) {
        if (codec == null || pcm.channels != channels || pcm.sampleRate != sampleRate) {
            stop()
            start(pcm.channels, pcm.sampleRate)
        }
        val encoder = codec ?: return
        var offset = 0
        val bytesPerUs = pcm.channels * 2.0 * pcm.sampleRate / 1_000_000.0
        while (offset < pcm.data.size) {
            val index = encoder.dequeueInputBuffer(10_000)
            if (index < 0) return
            val input = encoder.getInputBuffer(index) ?: return
            input.clear()
            val count = minOf(input.remaining(), pcm.data.size - offset)
            input.put(pcm.data, offset, count)
            val ptsUs = pcm.ptsUs + (offset / bytesPerUs).toLong()
            encoder.queueInputBuffer(index, 0, count, ptsUs, 0)
            offset += count
        }
    }

    private fun drain(info: MediaCodec.BufferInfo) {
        val encoder = codec ?: return
        while (true) {
            val index = encoder.dequeueOutputBuffer(info, 0)
            when {
                index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> format = encoder.outputFormat
                index < 0 -> return
                else -> {
                    val config = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
                    if (!config && info.size > 0) {
                        val out = encoder.getOutputBuffer(index)
                        if (out != null) {
                            val data = ByteArray(info.size)
                            out.position(info.offset)
                            out.get(data)
                            buffer.add(data, info.presentationTimeUs)
                        }
                    }
                    encoder.releaseOutputBuffer(index, false)
                }
            }
        }
    }

    private fun start(channels: Int, sampleRate: Int) {
        val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, sampleRate, channels).apply {
            setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
            setInteger(MediaFormat.KEY_BIT_RATE, 128_000 * channels / 2)
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 64 * 1024)
        }
        val encoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
        encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        encoder.start()
        codec = encoder
        this.channels = channels
        this.sampleRate = sampleRate
        // O áudio guardado era de outro formato.
        this.format = null
        buffer.clear()
    }

    private fun stop() {
        codec?.let {
            runCatching { it.stop() }
            runCatching { it.release() }
        }
        codec = null
    }

    fun release() {
        running = false
        queue.clear()
        thread.interrupt()
    }

    companion object {
        /** Uns 2 s de pedaços de 10 ms. */
        private const val QUEUE = 200
    }
}
