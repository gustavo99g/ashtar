/**
 * O microfone na entrada da sala. Abrir demora (a permissão, o dispositivo, publicar a trilha), e
 * nesse meio o botão de mutar já funciona, mas a sala ainda não existe para ele: só guarda a
 * escolha. Quem mutou nesse intervalo ficaria com o microfone aberto e o ícone de mutado.
 */
export async function openMicrophone(
	participant: { setMicrophoneEnabled: (enabled: boolean) => Promise<unknown> },
	/** Se a pessoa mutou (ou desligou o áudio) enquanto abria. */
	silenced: () => boolean,
): Promise<void> {
	await participant.setMicrophoneEnabled(true);
	if (silenced()) await participant.setMicrophoneEnabled(false);
}
