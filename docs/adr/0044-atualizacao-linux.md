# 0044 — A atualização no Linux

- **Status:** aceita (substitui o trecho da atualização da 0042)
- **Data:** 2027-01

## Contexto

Na 1.2.0, o app no Linux só avisava da versão nova e mostrava um comando do `pacman`, e ainda assim era preciso procurar
à mão. O comando também não funcionava: com o endereço direto (`pacman -U https://…`), o Arch exige uma assinatura GPG, e
o pacote não tem. O Kid perguntou se a atualização não era automática e aceitou um botão que baixa, pede a senha, instala
e reabre o app.

## Decisão

- **Procurar e baixar é sozinho, como no Windows:** ao abrir e a cada 3 horas, com o mesmo aviso no canto. O botão é
  **Atualizar**. Nada é instalado ao fechar o app, porque a janela da senha apareceria sem a pessoa pedir.
- **O release assina o pacote** com a chave do updater do Windows e publica `<pacote>.minisig` ao lado. Não é `.sig`, que
  o `pacman` leria como GPG. A versão e o nome do arquivo vão dentro da assinatura: um pacote antigo não passa por novo.
- **Quem instala é o próprio app como root**, pelo `pkexec ashtar --install-package <arquivo>`. Essa execução não confia
  em quem a chamou: lê o pacote, confere a assinatura e a versão, grava uma cópia numa pasta do root e chama o `pacman -U`
  nela. Instalar direto da pasta da pessoa deixaria outro programa trocar o arquivo depois da conferência.
- **A senha é sempre pedida** (`auth_admin` no `ashtar.policy`), sem guardar a autorização.
- **Sem a janela da senha** (nenhum agente do polkit rodando), a tela Aplicativo mostra o comando com o arquivo já
  baixado, que o `pacman` aceita.

## Alternativas consideradas

- **Um repositório do pacman:** o `pacman -Syu` atualizaria o Ashtar junto do sistema, mas exige mexer no `pacman.conf`,
  uma chave GPG, e o aviso de versão mínima da API continuaria sem botão.
- **Um serviço do systemd como root, sem senha:** instalaria sozinho, mas uma falha na conferência viraria acesso de root
  sem ninguém confirmar.
- **Uma cópia do app na pasta da pessoa:** dispensaria a senha, mas o Electron e as bibliotecas vêm do sistema.

## Consequências

- O pacote passa a depender do `polkit`. A janela da senha é do ambiente da pessoa (no Noctalia, um plugin).
- O pacote do Arch sai uns minutos depois do beta do Windows; até lá, o app no Linux se comporta como se não houvesse
  versão nova.
- Quem está na 1.2.1 ou antes instala a 1.2.2 pelo terminal uma última vez.
