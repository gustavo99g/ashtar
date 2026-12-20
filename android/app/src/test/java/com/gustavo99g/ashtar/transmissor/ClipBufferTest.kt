package com.gustavo99g.ashtar.transmissor

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files

class ClipBufferTest {
    private fun buffer(keepUs: Long = 10_000_000L) =
        VideoBuffer(Files.createTempDirectory("clipes").toFile(), keepUs)

    /** Um quadro por 100 ms, com um quadro-chave a cada 2 s, de `fromS` a `toS` segundos. */
    private fun VideoBuffer.fill(fromS: Int, toS: Int) {
        for (i in fromS * 10 until toS * 10) {
            val data = byteArrayOf(i.toByte(), (i shr 8).toByte(), 7)
            add(data, data.size, i * 100_000L, key = i % 20 == 0)
        }
    }

    @Test
    fun `sem quadro-chave antes, o quadro sai`() {
        val video = buffer()
        video.add(byteArrayOf(1), 1, 0, key = false)
        assertNull(video.select(30))
        video.add(byteArrayOf(2), 1, 100_000, key = true)
        assertEquals(1, video.select(30)!!.samples.size)
    }

    @Test
    fun `o corte começa no quadro-chave de antes do pedido`() {
        val video = buffer()
        video.fill(0, 9)
        val cut = video.select(5)!!
        // O último quadro é 8,9 s; 5 s antes é 3,9 s; o quadro-chave de antes é o de 2 s.
        assertEquals(2_000_000L, cut.startUs)
        assertEquals(8_900_000L, cut.endUs)
        assertTrue(cut.samples.first().key)
        val bytes = ByteArray(3)
        video.read(cut, cut.samples.last(), bytes)
        assertArrayEquals(byteArrayOf(89, 0, 7), bytes)
        video.release(cut)
    }

    @Test
    fun `os GOPs velhos saem, menos durante um corte`() {
        val video = buffer(keepUs = 4_000_000L)
        video.fill(0, 10)
        // A janela é de 4 s: o GOP de 4 s ainda cobre de 5,9 s para trás.
        assertEquals(3, video.segmentCount())
        val cut = video.select(120)!!
        assertEquals(4_000_000L, cut.startUs)
        video.fill(10, 20)
        assertEquals(8, video.segmentCount())
        video.release(cut)
        assertEquals(3, video.segmentCount())
    }

    @Test
    fun `o áudio guarda a janela e corta pelo tempo`() {
        val audio = AudioBuffer(keepUs = 1_000_000L)
        for (i in 0..30) audio.add(byteArrayOf(i.toByte()), i * 100_000L)
        assertEquals(listOf(20, 21, 22), audio.between(2_000_000L, 2_200_000L).map { it.data[0].toInt() })
        // Só os últimos 1 s (e o da borda) ficam.
        assertTrue(audio.between(0, 1_900_000L).isEmpty())
    }
}
