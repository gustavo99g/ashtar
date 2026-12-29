/**
 * O formato das mensagens com o Rust, o mesmo de `src-tauri/src/shell/frame.rs`:
 * `[u32 tamanho do cabeçalho][u32 tamanho do corpo][cabeçalho JSON][corpo]`, little-endian.
 */
"use strict";

const SIZES = 8;

/** Um quadro pronto para escrever no socket. */
function encode(header, body = Buffer.alloc(0)) {
	const json = Buffer.from(JSON.stringify(header));
	const sizes = Buffer.alloc(SIZES);
	sizes.writeUInt32LE(json.length, 0);
	sizes.writeUInt32LE(body.length, 4);
	return Buffer.concat([sizes, json, body]);
}

/** Devolve a função que recebe os pedaços do socket e chama `onFrame` a cada quadro completo. */
function decoder(onFrame) {
	let chunks = [];
	let size = 0;
	let needed = SIZES;

	return (chunk) => {
		chunks.push(chunk);
		size += chunk.length;
		// Só junta os pedaços quando o quadro chegou inteiro: um print grande vem em muitos.
		while (size >= needed) {
			const data = chunks.length === 1 ? chunks[0] : Buffer.concat(chunks);
			chunks = [data];
			const jsonSize = data.readUInt32LE(0);
			const total = SIZES + jsonSize + data.readUInt32LE(4);
			if (size < total) {
				needed = total;
				return;
			}
			const header = JSON.parse(data.toString("utf8", SIZES, SIZES + jsonSize));
			const body = data.subarray(SIZES + jsonSize, total);
			chunks = [data.subarray(total)];
			size -= total;
			needed = SIZES;
			onFrame(header, body);
		}
	};
}

module.exports = { encode, decoder };
