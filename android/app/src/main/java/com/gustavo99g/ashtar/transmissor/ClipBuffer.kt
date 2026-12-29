package com.gustavo99g.ashtar.transmissor

import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile

/**
 * Os últimos minutos do vídeo codificado para os clipes (ADR 0040), no disco: um arquivo por GOP
 * (de um quadro-chave ao próximo), com o índice de cada quadro na memória. Os GOPs que saem da
 * janela de [keepUs] são apagados. É o `VideoBuffer` do PC, em Kotlin.
 *
 * Enquanto um corte lê os arquivos ([select] até [release]), nada é apagado.
 */
class VideoBuffer(private val dir: File, private val keepUs: Long = KEEP_US) {
    /** Um quadro codificado: onde está e quando foi. */
    data class Sample(val segment: Long, val offset: Long, val size: Int, val ptsUs: Long, val key: Boolean)

    /** Os quadros de um corte, do quadro-chave do começo ao último. */
    class Selection(val samples: List<Sample>, internal val files: Map<Long, File>) {
        val startUs: Long get() = samples.first().ptsUs
        val endUs: Long get() = samples.last().ptsUs
        internal val open = HashMap<Long, RandomAccessFile>()
    }

    private class Segment(val id: Long, val file: File, var out: FileOutputStream?) {
        val samples = ArrayList<Sample>()
        var size = 0L
        val firstUs: Long get() = samples.first().ptsUs
    }

    private val segments = ArrayDeque<Segment>()
    private var nextId = 0L
    private var pins = 0

    init {
        dir.deleteRecursively()
        dir.mkdirs()
    }

    /** Guarda um quadro. Sem um quadro-chave antes, o quadro não tem como ser decodificado e sai. */
    @Synchronized
    fun add(data: ByteArray, size: Int, ptsUs: Long, key: Boolean) {
        if (key || segments.isEmpty()) {
            if (!key) return
            segments.lastOrNull()?.let { closeOut(it) }
            val id = nextId++
            val file = File(dir, "$id.h264")
            segments.addLast(Segment(id, file, FileOutputStream(file)))
        }
        val segment = segments.last()
        val out = segment.out ?: return
        out.write(data, 0, size)
        segment.samples.add(Sample(segment.id, segment.size, size, ptsUs, key))
        segment.size += size
        trim()
    }

    /** O tempo do quadro mais novo, ou `null` sem nenhum. */
    @Synchronized
    fun newestUs(): Long? = segments.lastOrNull()?.samples?.lastOrNull()?.ptsUs

    /**
     * Os quadros dos últimos [seconds] segundos, a partir do quadro-chave de antes do começo (o
     * clipe sai um pouco mais longo, nunca mais curto). `null` sem nenhum quadro. Chame [release]
     * depois de ler.
     */
    @Synchronized
    fun select(seconds: Int): Selection? {
        val newest = newestUs() ?: return null
        val from = newest - seconds * 1_000_000L
        val first = segments.lastOrNull { it.samples.isNotEmpty() && it.firstUs <= from }
            ?: segments.firstOrNull { it.samples.isNotEmpty() }
            ?: return null
        val chosen = segments.filter { it.id >= first.id }
        pins++
        return Selection(
            samples = chosen.flatMap { it.samples.toList() },
            files = chosen.associate { it.id to it.file },
        )
    }

    /** Lê os bytes de um quadro de uma [Selection]. */
    fun read(selection: Selection, sample: Sample, into: ByteArray): Int {
        val raf = selection.open.getOrPut(sample.segment) {
            RandomAccessFile(selection.files[sample.segment] ?: return 0, "r")
        }
        raf.seek(sample.offset)
        raf.readFully(into, 0, sample.size)
        return sample.size
    }

    /** Fim da leitura de um corte: os GOPs velhos voltam a poder sair. */
    @Synchronized
    fun release(selection: Selection) {
        selection.open.values.forEach { runCatching { it.close() } }
        selection.open.clear()
        if (pins > 0) pins--
        trim()
    }

    /** Apaga tudo (a transmissão acabou, ou o tamanho da imagem mudou). */
    @Synchronized
    fun clear() {
        segments.forEach { closeOut(it) }
        segments.clear()
        if (pins == 0) {
            dir.listFiles()?.forEach { it.delete() }
        }
    }

    /** Quantos GOPs estão guardados (para os testes). */
    @Synchronized
    fun segmentCount(): Int = segments.size

    /** Sai o GOP mais velho enquanto o seguinte já cobre a janela inteira. */
    private fun trim() {
        if (pins > 0) return
        val newest = segments.lastOrNull()?.samples?.lastOrNull()?.ptsUs ?: return
        while (segments.size > 1) {
            val second = segments[1]
            if (second.samples.isEmpty() || newest - second.firstUs < keepUs) break
            val old = segments.removeFirst()
            closeOut(old)
            old.file.delete()
        }
    }

    private fun closeOut(segment: Segment) {
        runCatching { segment.out?.close() }
        segment.out = null
    }

    companion object {
        /** 2 min (o clipe mais longo) e uma folga para o GOP do começo. */
        const val KEEP_US = 125_000_000L
    }
}

/** Os últimos minutos do áudio codificado (AAC), na memória: 2 min a 128 kbps são uns 2 MB. */
class AudioBuffer(private val keepUs: Long = VideoBuffer.KEEP_US) {
    data class Sample(val data: ByteArray, val ptsUs: Long)

    private val samples = ArrayDeque<Sample>()

    @Synchronized
    fun add(data: ByteArray, ptsUs: Long) {
        samples.addLast(Sample(data, ptsUs))
        while (samples.isNotEmpty() && ptsUs - samples.first().ptsUs > keepUs) samples.removeFirst()
    }

    /** Os pedaços de [fromUs] até [toUs], na ordem. */
    @Synchronized
    fun between(fromUs: Long, toUs: Long): List<Sample> = samples.filter { it.ptsUs in fromUs..toUs }

    @Synchronized
    fun clear() = samples.clear()
}
