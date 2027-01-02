<p align="center">
  <img src="assets/social-preview.png" alt="nyxar" width="640">
</p>

<p align="center">
  <a href="README.md"><img src="https://img.shields.io/badge/English-333?style=for-the-badge" alt="English"></a>
  <a href="README.ru.md"><img src="https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-333?style=for-the-badge" alt="Русский"></a>
  <a href="README.it.md"><img src="https://img.shields.io/badge/Italiano-fff?style=for-the-badge" alt="Italiano"></a>
</p>

<p align="center">
  <a href="https://github.com/nyxar-project/nyxar/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/nyxar-project/nyxar/ci.yml?branch=main&style=flat-square&label=CI&color=555" alt="CI"></a>
  <a href="https://github.com/nyxar-project/nyxar/releases/latest"><img src="https://img.shields.io/github/v/release/nyxar-project/nyxar?style=flat-square&color=333" alt="Release"></a>
  <a href="https://github.com/nyxar-project/nyxar/releases"><img src="https://img.shields.io/github/downloads/nyxar-project/nyxar/total?style=flat-square&color=333" alt="Downloads"></a>
  <a href="https://github.com/nyxar-project/nyxar/stargazers"><img src="https://img.shields.io/github/stars/nyxar-project/nyxar?style=flat-square&color=333" alt="Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-all%20rights%20reserved-333?style=flat-square" alt="License"></a>
  <img src="https://img.shields.io/badge/rust-2024-333?style=flat-square&logo=rust" alt="Rust">
</p>

<p align="center"><b>Un agente per il codice nel terminale, con qualsiasi modello.</b><br>
Claude · OpenAI · Gemini · OpenRouter · Ollama · LM Studio · qualsiasi API compatibile con OpenAI · MCP</p>

<p align="center"><a href="https://nyxar-project.github.io/nyxar/it/"><b>Sito di Nyxar CLI</b></a> · <a href="#installazione">Installazione</a> · <a href="ROADMAP.md">Roadmap</a> (in russo)</p>

<p align="center">
  <img src="assets/screenshot-chat.svg" alt="nyxar: modifica di un file con il diff" width="820">
</p>

nyxar legge e modifica i file, esegue comandi, cerca nel progetto e chiede il permesso prima di ogni passo rischioso. Un solo eseguibile in Rust, senza Node né Python. Un'interfaccia in bianco e nero nel terminale, con segnali colorati. E un pipistrello.

<p align="center">
  <img src="assets/yux.svg" alt="Yux, il pipistrello di nyxar: arriva in volo, aspetta, pensa, lavora, chiede il permesso, festeggia, dorme" width="720">
</p>

## Funzioni

- **Yux.** Il pipistrello sta accanto al campo di testo e mostra cosa fa nyxar: pensa, lavora, aspetta il permesso, festeggia o è stanco per i limiti. Scorre i file con gli occhi, scrive le modifiche con le ali, balla dopo un lavoro lungo e insegue una lucciola quando si annoia. Se non scrivi per un po', si addormenta a testa in giù. A Capodanno si mette il cappello. Puoi accarezzarlo con il mouse o con `/yux` e disattivarlo in `f2`.
- **Qualsiasi modello.** Claude (SDK ufficiale, adaptive thinking, effort), OpenAI, Gemini, OpenRouter, Ollama e LM Studio in locale, oppure un tuo indirizzo. Modello e fornitore si cambiano al volo con `/model`.
- **Dettatura.** Tieni premuto `f4` e parla: le parole compaiono subito nel campo di testo. Funziona con TinyASR di Telegram, in 75 lingue; la voce viene riconosciuta sul tuo computer e non esce da lì. La lingua della voce si sceglie a parte da quella dell'interfaccia.
- **Ricerca sul web.** Il modello trova da solo versioni recenti, documentazione ed errori, e risponde con i link. Funziona con qualsiasi modello, anche locale. [Come funziona e quanto costa](#ricerca-sul-web).
- **Più modelli su un solo compito.** `/team aggiungi l'esportazione in CSV con i test`: il modello principale divide il lavoro, gli altri svolgono le loro parti nello stesso momento, poi lui controlla il risultato e mette tutto insieme. Con `/team` senza compito scegli chi aiuta; i modelli possono essere di fornitori diversi. Vedi cosa fa ciascuno e quanto costa. Due modelli non modificano mai lo stesso file insieme, e `/rewind` annulla il lavoro di tutta la squadra.
- **Accesso con un account.** `/login` apre il browser, accedi e nyxar si collega da solo. Non c'è nessuna chiave da copiare. Un account OpenRouter comprende Claude, GPT, Gemini e modelli gratuiti. Con un account ChatGPT i modelli GPT usano il tuo piano Plus o Pro.
- **Chiavi nell'archivio del sistema.** Per usare direttamente Claude, GPT e Gemini, `/login` apre nel browser la pagina delle chiavi. Crea lì una chiave e copiala: nyxar la verifica e si collega. Su Windows si accorge da solo della chiave copiata, su macOS e Linux la incolli tu. La chiave resta in Windows Credential Manager, macOS Keychain o Secret Service, non in un file.
- **Permessi sotto controllo.** Modalità ask, auto-edit, plan e bypass. Prima dell'avvio vedi il comando per intero; se è lungo, lo scorri con `pgup` e `pgdn`. Puoi consentire una volta, consentire per la sessione, oppure rifiutare e spiegare cosa fare invece. Per ogni file fuori dalla cartella del progetto nyxar chiede a parte, anche solo per leggerlo.
- **Cronologia e ritorno.** Le sessioni restano sul tuo disco, in SQLite. Ci sono `/resume` con la ricerca, il fork e `nyxar -c`. `/rewind` riporta file e conversazione a qualsiasi richiesta.
- **Soldi e contesto sempre visibili.** Token e costo si contano in tempo reale. Ci sono un limite di spesa, l'indicatore del contesto e la compattazione automatica.
- **Aspetta da solo la fine dei limiti.** Quando il fornitore chiede di attendere, nyxar mostra il conto alla rovescia e ripete la richiesta. `esc` interrompe l'attesa.
- **Codice facile da leggere.** Nelle risposte la sintassi è colorata e nei diff risaltano le parole cambiate.
- **Screenshot e immagini.** `ctrl+v` allega l'immagine dagli appunti, `alt+s` cattura lo schermo, e puoi trascinare un file nella finestra. Le immagini grandi si riducono da sole fino alla dimensione accettata dal modello.
- **Incolla senza sorprese.** Un testo di più righe arriva intero e non invia nulla da solo. Se è lungo diventa un'etichetta, ma il modello lo riceve tutto.
- **Il colore mostra lo stato.** Verde: fatto. Rosso: errore. Giallo: un limite, un rifiuto o il contesto quasi pieno. Accanto c'è sempre un segno `✓` `✗` `⚠`, quindi tutto è chiaro anche con `NO_COLOR`.
- **Impostazioni a portata di mano.** `f2` apre un menu: lingua (inglese, russo, italiano), tema, sei palette per i segnali, dettatura, scorciatoie, modello, permessi, budget. Ogni modifica si salva subito.
- **Si aggiorna sul posto.** Quando esce una nuova versione, nyxar lo segnala sopra il campo di testo. `/update` la scarica, la installa e ti riporta alla stessa conversazione.
- **Scrittura comoda.** `@file` con completamento, `!comando` per la shell, testo su più righe con annullamento, cronologia con `ctrl+r`, coda dei messaggi. Le scorciatoie funzionano anche con la tastiera russa.
- **Estendibile.** Server MCP, comandi slash personali in Markdown, hook, profili, un fornitore di riserva.
- **Per script e CI.** `nyxar -p "..." --json`.

<p align="center">
  <img src="assets/screenshot-team.svg" alt="Una squadra: più modelli lavorano allo stesso compito" width="820">
</p>

nyxar può dividere un compito grande tra subagenti: fino a sei copie dello stesso modello lavorano insieme, e nella chat vedi cosa fa ciascuna e cosa ha cambiato. Alcune cercano e leggono soltanto, altre modificano i file con gli stessi permessi dell'agente principale. nyxar li avvia da solo quando serve, oppure su richiesta: `/agents compito`.

Per i compiti più difficili c'è `/ultracode`: il modello riflette quanto serve, distribuisce il lavoro a un massimo di dodici subagenti insieme e fa controllare il risultato ad altri subagenti. I subagenti funzionano con qualsiasi modello. Il consumo di token è sensibilmente maggiore; per tornare al lavoro normale basta `/effort high`.

`/btw` divide la finestra in due: a destra una chat in cui fare domande sul lavoro e sul codice, a sinistra nyxar continua il compito. La risposta arriva subito, senza aspettare la fine del lavoro, e questa conversazione non entra nel contesto del compito. `tab` o un clic passa da una chat all'altra, `esc` chiude quella di destra; il prossimo `/btw` la riapre dallo stesso punto.

<p align="center">
  <img src="assets/screenshot-btw.svg" alt="Chat laterale: una domanda sul codice mentre nyxar lavora al compito" width="820">
</p>

<p align="center">
  <img src="assets/screenshot-models.svg" alt="Scelta del modello" width="49%">
  <img src="assets/screenshot-permission.svg" alt="Richiesta di permesso" width="49%">
</p>

<p align="center">
  <img src="assets/screenshot-attach.svg" alt="Uno screenshot e un testo lungo nel campo di testo" width="820">
</p>

<p align="center">
  <img src="assets/screenshot-settings.svg" alt="Il menu delle impostazioni" width="620">
</p>

Gli screenshot sono fotogrammi reali dell'interfaccia di nyxar, in inglese e con contenuti di esempio.

## Installazione

**Windows** (PowerShell). Aggiunge nyxar al PATH e crea un collegamento nel menu Start:

```powershell
irm https://raw.githubusercontent.com/nyxar-project/nyxar/main/install.ps1 | iex
```

**macOS / Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/nyxar-project/nyxar/main/install.sh | sh
```

**Dai sorgenti** (serve una versione stable recente di Rust, https://rustup.rs):

```sh
cargo install --git https://github.com/nyxar-project/nyxar nyxar --locked
```

Gli archivi pronti per Windows, Linux (x86_64, arm64) e macOS (Intel, Apple Silicon) sono nella pagina [Releases](https://github.com/nyxar-project/nyxar/releases).

## Per iniziare

```sh
nyxar                                   # modalità interattiva; al primo avvio si apre /login
nyxar -c                                # continua l'ultima sessione in questa cartella
nyxar -p "spiega src/main.rs"           # una sola richiesta, senza interfaccia
nyxar -p "trova i TODO" --json          # eventi JSON per script e CI
nyxar -p "aggiungi i test" --team       # il compito lo svolgono tutti i modelli di team
nyxar login                             # accedi a OpenRouter dal browser
nyxar login chatgpt                     # lo stesso con il tuo piano ChatGPT
nyxar doctor                            # controlla chiavi, rete e MCP
nyxar update                            # aggiorna all'ultima versione
```

Il modo più semplice per iniziare: `/login`, «OpenRouter», accesso dal browser. nyxar attiva subito i modelli gratuiti; un altro si sceglie in `/model`. I modelli a pagamento scalano il credito di OpenRouter. Se nyxar gira su un server via SSH, apri il link sul tuo computer e incolla il codice di quella pagina.

Hai ChatGPT Plus o Pro? Scegli «ChatGPT» in `/login`: le richieste usano il tuo piano e non serve una chiave API. È l'[accesso con ChatGPT](https://developers.openai.com/siwc) ufficiale di OpenAI, ancora in anteprima. Quanto resta del piano e il limite per nyxar si vedono nelle [impostazioni di ChatGPT](https://chatgpt.com/settings/usage). Per uscire c'è `/logout`.

Per usare Claude direttamente serve una chiave API della Claude Console: `/login`, «Anthropic», e la pagina per crearla si apre nel browser. Non c'è altro da installare. Vanno bene anche la variabile `ANTHROPIC_API_KEY` e un accesso già fatto con `ant auth login`. Non si può accedere con un abbonamento Claude Pro o Max: Anthropic non lo permette ai programmi di terze parti. Nemmeno Google permette a nyxar di usare un piano Gemini, quindi per Gemini serve una chiave o OpenRouter.

<p align="center">
  <img src="assets/screenshot-signin.svg" alt="Accesso a OpenRouter dal browser" width="820">
</p>

## Dettatura

<p align="center">
  <img src="assets/screenshot-voice.svg" alt="Dettatura: Yux ascolta, le parole compaiono nel campo di testo" width="820">
</p>

Tieni premuto `f4`, di' cosa bisogna fare e rilascia. Con una pressione breve la registrazione continua fino alla pressione successiva. Il pulsante «Voce» sotto il campo di testo fa lo stesso. Durante la registrazione `enter` invia subito la richiesta, `esc` cancella ciò che hai detto.

Alla prima pressione nyxar propone di scaricare il modello della tua lingua, 30–40 MB da huggingface.co. Da quel momento il riconoscimento funziona senza internet. La lingua si sceglie in `/voice` o in `f2`, e anche il tasto. Su Linux per registrare serve uno di questi programmi: `parec`, `arecord` o `rec`.

Alcuni terminali non segnalano quando un tasto viene rilasciato. In quel caso la registrazione dura finché il tasto si ripete, o fino alla seconda pressione.

## Ricerca sul web

Chiedi «qual è la versione più recente di tokio?» e il modello cerca sul web. Prima di cercare, nyxar chiede il permesso e mostra la ricerca e a chi viene inviata. A cercare è il fornitore del tuo modello, con la stessa chiave o lo stesso account:

| Fornitore | Prezzo di una ricerca, oltre ai token |
|---|---|
| Claude, OpenAI | 1 centesimo di dollaro |
| Abbonamento ChatGPT | nessun prezzo a parte, consuma l'abbonamento |
| OpenRouter | circa 0,7 centesimi |
| Gemini | 5000 al mese gratis, poi 1,4 centesimi; serve una chiave con la fatturazione attiva |
| DeepSeek, Z.ai | 0,075 centesimi, 1 centesimo |

nyxar aggiunge questo prezzo al costo della chat, tranne per le ricerche di Gemini oltre quelle gratuite.

Tutti gli altri modelli, compresi Ollama e LM Studio, cercano con [Exa](https://exa.ai): la ricerca esce dal tuo computer e arriva lì. È gratis e senza chiave, ma il numero di ricerche è limitato. Quando finiscono, nyxar cerca con un altro fornitore collegato: ChatGPT, Claude, OpenAI o OpenRouter. Se non ce n'è nessuno, metti una [chiave Exa](https://dashboard.exa.ai/mcp-key) gratuita nella variabile `EXA_API_KEY`.

## Tasti

Ogni combinazione qui sotto con `ctrl`, `alt` o `f1`–`f12`, tranne `ctrl+v`, `ctrl+c` e `ctrl+j`, si può cambiare in `/keys`.

| Tasto | Azione |
|---|---|
| `enter` | invia; mentre nyxar lavora, il messaggio va in coda |
| `shift+enter`, `alt+enter`, `ctrl+j`, `\` e `enter` | nuova riga |
| `ctrl+v` | incolla; un testo lungo si ripiega, incollarlo di nuovo lo riapre |
| `ctrl+v` o `alt+v` | allega l'immagine dagli appunti |
| `f4` | tieni premuto e parla |
| `alt+s` | cattura lo schermo e allega |
| `alt+c` | copia l'ultima risposta |
| `ctrl+z`, `ctrl+y` | annulla e ripristina una modifica nel campo di testo |
| `shift+tab` | modalità: ask → auto-edit → auto-accept → plan |
| `esc` | chiude il riquadro del comando, interrompe; con il campo vuoto torna indietro (`/rewind`) |
| `ctrl+r` | cerca nella cronologia dei messaggi |
| `ctrl+o` | espande diff, output, testi incollati e ragionamenti |
| `ctrl+t` | elenco dei compiti |
| `/btw`, `tab` | apre la chat laterale; passa da una chat all'altra |
| `@percorso` | allega un file o un'immagine |
| `!comando` | esegue nella shell; l'output va nella richiesta successiva |
| rotella, `pgup`, `pgdn` | scorre la conversazione |
| trascinare con il mouse | seleziona il testo e lo copia |
| doppio, triplo clic | copia una parola, un paragrafo |
| `f1`, `f2` | aiuto e impostazioni |
| `f3` | ricalcola il prezzo della chat |

Il testo selezionato finisce negli appunti appena rilasci il pulsante: senza rientri, bordi né numeri di riga, e le righe spezzate dalla larghezza della finestra tornano unite. Se trascini verso il bordo superiore della chat o sotto quello inferiore, la chat scorre. `ctrl+c` copia di nuovo la selezione, `esc` la toglie. Con `shift` premuto selezioni qualsiasi cosa con il terminale stesso; per lasciargli del tutto il mouse, usa «Mouse» in `f2`.

## Comandi

`/login` `/model` `/team` `/agents` `/effort` `/ultracode` `/mode` `/plan` `/resume` `/new` `/fork` `/rewind` `/compact` `/context` `/btw` `/compare` `/cost` `/recount` `/usage` `/todos` `/diff` `/commit` `/init` `/title` `/export` `/mcp` `/permissions` `/profile` `/theme` `/lang` `/doctor` `/settings` `/paste` `/screenshot` `/voice` `/keys` `/copy` `/update` `/yux` `/clear` `/quit`

Per scegliere bastano le prime lettere: `/effort hi`, `/mode pl`, `/model qw`. Da soli, `/effort`, `/mode`, `/lang` e `/profile` mostrano un elenco. Il modello scelto resta in tutte le chat e dopo il riavvio.

`f3` o `/recount` ricalcola il prezzo della chat con i prezzi impostati in `f2`. Le chat precedenti alla 0.9.2 non dicono quanto ingresso veniva dalla cache: nyxar prende la quota dalle chat più recenti con lo stesso modello, e `/recount 90` la imposta a mano, in percentuale. `/recount back` ripristina il costo registrato.

Ogni modello può avere la sua dimensione del contesto. `/context` mostra quanto contiene il modello attuale, da dove viene il numero e quanto è occupato. `/context 200k` la imposta, `/context qwen3 32k` la imposta per un altro modello, `/context auto` torna a quella automatica. Nell'elenco dei modelli `ctrl+k` fa lo stesso per quello scelto. L'impostazione vale per tutti i modelli il cui nome comincia così; vince la corrispondenza più lunga.

All'85% del contesto nyxar riassume la conversazione, anche a metà di un'attività, e continua il lavoro. Senza impostazione prende la dimensione dal provider. Ollama e LM Studio dicono quanto hanno dato davvero al modello, e vale il numero più piccolo. Ollama spesso ne dà poco: aumentalo in Ollama stesso, `OLLAMA_CONTEXT_LENGTH=64000 ollama serve`.

La risposta di un comando e l'output di `!comando` compaiono in un riquadro sopra il campo di testo e restano visibili mentre nyxar scrive. `esc` o il comando successivo lo chiude; un output lungo si scorre con la rotella o con `pgup`, `pgdn`.

I tuoi comandi sono file Markdown in `.nyxar/commands/nome.md` (nel progetto) o nella cartella `commands/` della configurazione. `$ARGUMENTS` viene sostituito dal testo dopo il comando.

## Configurazione

Le cose principali si cambiano nel menu `f2`. Il resto sta in un file: lo apre «File config» nello stesso menu, e `nyxar config` ne mostra il percorso. Le modifiche salvate valgono subito; il riavvio serve solo ai server MCP. Un esempio:

```toml
provider = "anthropic"
model = "claude-opus-5-5"
effort = "high"                # low | medium | high | xhigh | max | ultracode
permission_mode = "ask"        # ask | auto | plan | bypass
language = "it"                # it, en o ru
palette = "traffic"            # traffic | neon | acid | amber | classic | soft
budget_usd = 5.0
temperature = 0.7              # da 0 a 2; Claude non la accetta
allow_commands = ["cargo test", "git status"]
allow_folders = ["../shared"]   # cartelle fuori dal progetto per cui non serve chiedere
fallback_provider = "openrouter"
fallback_model = "anthropic/claude-sonnet-5-5"
small_model = "claude-haiku-5-5"   # per i titoli delle sessioni
team = ["openai/gpt-5.1", "openrouter/google/gemini-2.5-pro"]   # chi aiuta con /team
mouse = true                   # scorrimento con la rotella e selezione del testo
paste_lines = 5                # i testi più lunghi si ripiegano; 0: mai
check_updates = true           # cerca nuove versioni
pet = true                     # il pipistrello Yux accanto al campo di testo
voice = true                   # dettatura
voice_language = "en"          # lingua della voce; se manca, quella dell'interfaccia

[keys]                         # le tue scorciatoie; /keys mostra tutti i nomi
voice = "ctrl+space"

[context_windows]              # dimensione del contesto di un modello; anche /context
qwen3 = 32768                  # inizio del nome del modello = token

[max_tokens]                   # la risposta più lunga; se manca, quanto permette il fornitore
qwen3 = 8192

[prices]                       # dollari per milione di token: [input, output]
"deepseek/deepseek-chat" = [0.27, 1.10]

[cache_prices]                 # lo stesso per l'input dalla cache del provider
"deepseek/deepseek-chat" = 0.07

[profiles.cheap]
model = "claude-haiku-5-5"
effort = "low"

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_TOKEN = "..." }

[hooks]
post_tool = ["cargo fmt"]
```

In una squadra ogni modello consuma i propri token, quindi un compito con `/team` costa più di uno normale. `budget_usd` conta la spesa di tutti insieme. I permessi della squadra sono comuni: la modalità è la stessa e in ogni domanda si vede quale modello chiede.

nyxar chiede a GitHub se ci sono nuove versioni all'avvio e poi una volta all'ora. La richiesta contiene solo la versione di nyxar, e senza `/update` non viene installato nulla. Il controllo si disattiva in `f2`.

Un comando di `allow_commands` passa senza domande solo se è da solo: con `&`, `|`, `;`, parentesi, reindirizzamenti o un a capo nyxar chiede comunque. Non c'è una sandbox: un comando consentito gira con i tuoi permessi e vede gli stessi file che vedi tu. In modalità bypass (auto-accept) non ci sono domande.

La variabile `NYXAR_HOME` indica la cartella che contiene sia la configurazione sia le sessioni.

nyxar prende le istruzioni per il progetto da `NYXAR.md` o `AGENTS.md` (nel percorso dalla radice del repository alla cartella attuale) e dal `NYXAR.md` globale nella cartella della configurazione.

## Statistiche

<a href="https://star-history.com/#nyxar-project/nyxar&Date">
  <img src="https://api.star-history.com/svg?repos=nyxar-project/nyxar&type=Date&theme=dark" alt="Star history" width="600">
</a>

## Contribuire

Errori e idee vanno nelle [Issues](https://github.com/nyxar-project/nyxar/issues). Come compilare nyxar e inviare modifiche è spiegato in [CONTRIBUTING.md](CONTRIBUTING.md) (in russo). Per le vulnerabilità segui le istruzioni di [SECURITY.md](SECURITY.md) (in inglese).

## Licenza

Tutti i diritti riservati; le condizioni sono nel file [LICENSE](LICENSE). In breve: nyxar è gratuito, puoi leggere, compilare e modificare il codice per te, farne un fork su GitHub e inviare pull request. Senza un permesso scritto non puoi portare il codice in altri progetti, venderlo o spacciarlo per tuo. Le versioni fino alla 0.4.1 compresa sono uscite con licenza MIT. Il codice di terzi dentro nyxar e le sue licenze sono elencati in [THIRD-PARTY.md](THIRD-PARTY.md).
