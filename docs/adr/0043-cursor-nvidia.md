# 0043 — O cursor na tela cheia dos jogos OpenGL com NVIDIA

- **Status:** aceita, provisória (falta confirmar com o Brotato numa placa NVIDIA)
- **Data:** 2027-01

## Contexto

Ao transmitir o Brotato em tela cheia, o cursor some só para quem joga; quem assiste vê. Aconteceu com uma RTX 3060 e
uma GTX 1660, e não com a RX 9060 XT do Kid. Desligar o Mostrar o cursor e transmitir a tela inteira não resolveram; o
modo janela resolve.

A causa provável, pelos relatos de outros apps de captura (`ihyajb/reclip#4` e
`microsoft/Windows.UI.Composition-Win32-Samples#128`): em tela cheia, o jogo OpenGL vai direto para o monitor, fora do
compositor do Windows, e durante a captura pelo WGC o Windows desenha o cursor no compositor, embaixo do jogo. A opção
"Vulkan/OpenGL present method" do driver, em "Prefer layered on DXGI Swapchain", faz o jogo passar pelo compositor.

Kid (01/01/2027): "queria algo automatico sem fazer os usuarios terem que editar coisa na maquina deles". Escolheu no
cartão mudar só os jogos que precisam, e não a configuração global.

## Decisão

- Com um jogo reconhecido em primeiro plano que usa o OpenGL da NVIDIA, o Ashtar liga a opção no perfil **daquele jogo**,
  pela NVAPI (`nvapi64.dll`, DRS, opção `0x20D690F8` = 1). Sem perfil para o `.exe`, cria o "Ashtar: <jogo>".
  O `.exe` vai com o caminho inteiro, para não pegar outro programa de mesmo nome.
- O OpenGL da NVIDIA é reconhecido pela janela escondida `NVOpenGLPbuffer` que o driver cria no processo. Nada abre o
  processo do jogo, por causa dos anti-cheats.
- **Uma vez só por jogo** (`cursor_fixed` no `activity.json`): quem desfizer no painel da NVIDIA fica com o dele. Um valor
  que a pessoa já tinha escolhido para o jogo também fica.
- O driver lê o perfil quando o jogo abre: vale a partir da próxima vez, e um aviso no app diz isso.
- Uma falha (sem driver, driver que pede administrador) só vai para o log, e o jogo segue como estava.

## Alternativas consideradas

- **A opção global da NVIDIA:** valeria já na primeira vez, mas muda todos os jogos OpenGL e Vulkan da pessoa.
- **Capturar pelo DXGI Desktop Duplication:** não mexe no driver, mas há relatos de imagem congelada com jogos OpenGL em
  tela cheia no Windows 11 24H2 e mais novos.
- **Só avisar para usar o modo janela:** o Kid quis algo automático.

## Consequências

- O Ashtar muda uma configuração do driver de quem usa. Para desfazer: Painel de Controle da NVIDIA › Gerenciar as
  configurações em 3D › Configurações do programa › o jogo › Restaurar. Desinstalar o Ashtar não desfaz.
- Com o "Mostrar o jogo detectado" desligado, a tarefa não roda e o ajuste não acontece.
- Jogos em Vulkan ficam de fora até haver um jeito de reconhecê-los sem abrir o processo.
- Jogos DirectX com "Desabilitar otimizações de tela inteira" marcado têm o mesmo sintoma por outra causa, e não mudam.
