# Changelog

## [2.1.1] — 2026-12-17 — Contesto minimo per le pagine dense

### Bug corretti

- Con il contesto predefinito e poca RAM libera, llama.cpp 1.2.0 poteva ridurre il contesto a 4096 token: una pagina densa ne usa fino a 4089 e sarebbe stata troncata o rifiutata. Ora il contesto non scende sotto i 16384 token, e nelle impostazioni l'opzione si chiama «Automatico (min. 16384 token)». Tolta l'opzione da 8192 token, troppo piccola per una pagina densa (un valore già salvato resta selezionabile).
- Un `llama-server` compilato prima della 1.2.0 non rifiuta più di partire: le opzioni nuove (risoluzione delle immagini e contesto minimo) gli arrivano come variabili d'ambiente, che ignora. Le variabili `LLAMA_ARG_*` impostate nella shell non modificano più il server avviato dall'app.

## [2.1.0] — 2026-12-17 — Interfaccia a 120 Hz e OCR più veloce

### Miglioramenti

- llama.cpp aggiornato alla 1.2.0: l'OCR di una pagina è da 1,8 a 2,6 volte più veloce (sui documenti di prova da 95 a 53 s, da 48 a 22 s e da 59 a 23 s), con lo stesso testo riconosciuto. Le pagine vengono ancora lette alla piena risoluzione supportata da GLM-OCR.
- Con il contesto predefinito il server usa solo la memoria libera: con poca RAM la GPU non va più in errore (`DEVICE_LOST`) durante l'OCR.
- Ogni interazione dell'interfaccia resta sotto gli 8,3 ms di un fotogramma a 120 Hz: il cambio pagina passa da 300 a 6 ms, il passaggio del mouse sui pulsanti da 65 a 0,3 ms, lo scorrimento e il ridimensionamento della finestra da 50–80 a 2–5 ms.
- Il testo riconosciuto arriva a schermo in 2 ms per pagina invece di 117 ms, e il Log si aggiorna in 3 ms invece di 62 ms: i testi lunghi disegnano solo le righe visibili.
- La memoria usata scende da 97 a 55 MB al picco e da 44 a 33 MB a riposo.
- Il salvataggio delle impostazioni non blocca più la finestra.
- Il miglioramento e la decodifica delle immagini per l'OCR sono circa tre volte più veloci.

### Bug corretti

- Nel Log tornano visibili la casella di selezione, le linee di separazione e gli anelli colorati di stato.
- Nei riquadri di testo una parola più larga del riquadro va a capo invece di essere tagliata.

### Installazione e sviluppo

- `install.sh` ricompila `llama-server` alla revisione 1.2.0 (circa 15 minuti, una volta sola).

### Sicurezza

- Aggiornato `serde_json` alla 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650, RUSTSEC-2026-0659).

## [2.0.2] — 2026-12-05 — Riga di comando e finestra del tray

### Bug corretti

- `glm-ocr --version` e `glm-ocr --help` stampano la versione e l'aiuto invece di aprire l'interfaccia; un'opzione sconosciuta viene segnalata. I file passati come argomento restano ignorati, e dopo `--` qualunque argomento.
- Su Wayland, cliccando l'icona nel tray (anche subito dopo aver chiuso la finestra) la nuova finestra compare solo dopo che la vecchia si è chiusa: non si vedono più per un istante due finestre.

## [2.0.1] — 2026-12-03 — Correzioni dell'audit

### Bug corretti

- L'app non si chiude più all'improvviso elaborando file con nomi accentati. Un errore interno durante un OCR ora ferma solo quell'OCR.
- I PDF malformati non bloccano più l'OCR: i comandi Poppler hanno un tempo massimo e si possono annullare.
- Riaprire GLM OCR mentre è nel tray mostra la finestra esistente, invece di avviare una seconda copia che esauriva la memoria.
- Il testo interrotto al limite di token viene segnalato ("Testo incompleto"), anche per i singoli documenti di un batch.
- Se una pagina non viene riconosciuta, le altre non vanno perse: al suo posto resta un segnaposto. Se `llama-server` si arresta, viene riavviato e si riprende dalla pagina interrotta.
- Le immagini trasparenti vengono lette su fondo bianco, le foto ruotate (EXIF) vengono raddrizzate e il formato è riconosciuto dal contenuto, non dall'estensione.
- I TIFF a più pagine vengono letti per intero.
- Le immagini oltre 4096 px vengono ridotte senza perdere i tratti sottili.
- Con un proxy di sistema configurato, i documenti non escono più dal computer.
- Il salvataggio funziona anche su chiavette FAT/exFAT e con nomi molto lunghi; i file hanno i permessi standard.
- La cartella di output predefinita segue la cartella Documenti del sistema (una scelta già salvata resta invariata).
- Trascinando più file insieme (X11) vengono presi tutti. Su Wayland il trascinamento non è supportato dalla libreria grafica e non viene più suggerito.
- Stati e avvisi corretti dopo un riavvio del server, un annullamento a fine caricamento e un batch con errori.
- File con spazi, `~` o caratteri non UTF-8 nel nome vengono accettati.

### Miglioramenti

- Interfaccia aggiornata a `iced` 0.14: all'avvio non compare più la finestra vuota "winit window" e la memoria a riposo scende da 34 a 27 MiB.
- Il cambio pagina passa da circa 250 ms a 10 ms (50 ms per il Log): la finestra viene ridisegnata una volta sola, invece che una volta per ogni area modificata.
- I percorsi lunghi non escono più dal campo "Directory output" e i simboli di "Dettagli tecnici" e dei menu non compaiono più come rettangoli vuoti.
- Il download dei modelli mostra la percentuale, si interrompe se il server non risponde e parte solo se la GPU è disponibile.
- Rimossa l'opzione di contesto da 4096 token, troppo piccola per una pagina A4 (chi l'ha già scelta la mantiene).
- Le righe di log riportano anche la data.

### Installazione e sviluppo

- `install.sh` ricompila `llama-server` quando la revisione pinnata cambia.
- `llama-server` viene cercato prima accanto all'eseguibile e mai nella directory corrente.
- Il `PKGBUILD` compila e viene verificato in CI, insieme ad audit delle dipendenze e `shellcheck`.
- Le crate condivise arrivano da GitHub: non serve più clonare `rust-suite-common` accanto al progetto.
- Aggiunti il file `LICENSE` (MIT) e test per server, download, TIFF, istanza unica e logica dell'interfaccia.

## [2.0.0] — 2026-11-29 — Riscrittura nativa completa in Rust

### Architettura e prestazioni

- Riscrittura integrale da Python/PySide6 QML a **Rust nativo** suddiviso in 4 crate (`ocr-core`, `ocr-image`, `ocr-runtime`, `ocr-ui`) basate sulle crate condivise `rust-suite-common` (`suite-platform`, `suite-dbus`, `suite-process`, `suite-ui`).
- Interfaccia **Dark Neumorphism** su `iced::daemon` + `tiny-skia` fedele al pixel alla versione 1.1.0 (porting 1:1 dello shader `neumorphic.frag`, stesse viste `OCR`, `Batch`, `Log`, `Impostazioni`, breakpoint `900/620 px`, scorciatoie `Ctrl+O` / `Ctrl+Enter` / `Ctrl+Shift+C` / `Ctrl+V` / `Ctrl+Q` / `Esc`, drag & drop, dialoghi nativi XDG Portal e system tray `ksni` con close-to-tray).
- Preprocessing contrasto BT.601 **in-place su `&mut [u8]`** con LUT 256 voci: elimina il picco NumPy float32 da +206 MiB (4× più veloce su 4K: `48.5 ms` vs `194 ms`).
- Rendering PDF migrato a Poppler (`pdfinfo` + `pdftoppm`), MIT-compatibile, isolato da crash di PDF corrotti e cancellabile istantaneamente senza RAM persistente in-process.
- Sottoprocesso `llama-server` gestito tramite `suite-process` (thread spawner dedicato con `setsid` + `PR_SET_PDEATHSIG=SIGKILL` + `killpg` teardown e ambiente oneAPI/SYCL isolato).
- Compatibilità al 100% con configurazione esistente (`$XDG_CONFIG_HOME/glm-ocr/settings.json`), cache GGUF e sidecar `.verified` (`$XDG_CACHE_HOME/glm-ocr/models/gguf`) e output collision-free `hard_link(2)`.

### Benchmark Prima (1.1.0 Python) vs Dopo (2.0.0 Rust)

- **Cold start**: `479 ms` → **`17 ms`** (28.2× più veloce)
- **Chiusura ordinata `SIGTERM`**: `116 ms` → **`3 ms`** (38.7× più veloce)
- **RAM Idle Wayland (`Pss`)**: `159.2 MiB` → **`33.9 MiB`** (-78.7%, 8 thread vs 31, CPU idle `0.00%`)
- **Spazio su disco**: `.venv` `555 MiB` → binario release **`14 MiB`** (installazione completa in `~/Programmi/OCR_at_home` da `1.3 GiB` a `191 MiB` incluso `llama-server` SYCL)

## [1.1.0] — 2026-11-25

### Interfaccia

- Nuova interfaccia Qt Quick (QML) che replica al pixel la precedente UI HTML/CSS (stessi token, layout e breakpoint 900/620 px). Lo stato della vista vive in `ui/backend.py`, testabile senza scene graph. Rispetto a Qt WebEngine la memoria scende da ~360 a ~190 MiB PSS e da 5 processi a 1.
- Ombre neumorfiche esterne e interne riprodotte con uno shader (`ui/qml/shaders/neumorphic.frag`) che applica la stessa matematica delle `box-shadow` CSS.
- Unica differenza voluta: il pulsante di chiusura del messaggio resta in alto a destra (nel web finiva sotto i dettagli per un difetto della griglia CSS).
- Rimossi il selettore "Lingua OCR" (mai usato dall'OCR) e la "confidenza" (llama.cpp non la fornisce).
- Nuova impostazione "Contesto llama-server": il default resta quello di llama.cpp, ma si può limitare il contesto (es. 16384 token) per ridurre la memoria GPU; si applica al prossimo caricamento del modello.

### Bug corretti

- `llama-server` veniva ucciso alla fine del thread che l'aveva avviato (`PR_SET_PDEATHSIG` è legato al thread): ogni OCR pagava un riavvio completo del server e, sotto carico GPU, poteva portare a `DEVICE_LOST`. Ora tutti gli avvii passano da un thread dedicato a vita di processo.
- Un `settings.json` malformato (es. `[]`) impediva l'avvio; valori di tipo errato venivano accettati. Ora la validazione è per campo, con fallback al default.
- Il caricamento del modello teneva un lock interrogato dal thread GUI (possibile blocco dell'interfaccia con l'auto-unload attivo) e la chiusura durante il primo download attendeva la fine del download.
- Il salvataggio per pagine dei PDF nel batch ri-analizzava il testo combinato: testo OCR contenente `--- Pagina N ---` poteva rompere la divisione. Le pagine ora viaggiano strutturate.
- PDF cifrati o corrotti venivano segnalati come "senza pagine"; gli errori OCR comparivano come "Impossibile caricare il modello".
- Le immagini incollate dagli appunti di una sessione andata in crash restavano in cache: ora vengono rimosse all'avvio successivo.

### Sicurezza e installazione

- Pillow portato a 13.x (42 advisory note sulla 12.3). `pip-audit` gira in CI.
- Modelli GGUF scaricati da una revisione Hugging Face pinnata e verificati con SHA-256 (una sola volta per file).
- Rilevamento SYCL solo tramite `llama-server --list-devices` (niente euristiche con falsi positivi); `ONEAPI_DEVICE_SELECTOR` dell'utente rispettato.
- `install.sh` installa solo `PySide6-Essentials` e ripulisce i venv con WebEngine; `.cache/` (build di llama.cpp) è ignorata da git; `Exec=` del `.desktop` quotato.
- `PKGBUILD` diventa un pacchetto da git con versione calcolata e include la UI QML.

### Pulizia

- Rimossi codice morto, API di compatibilità mai usate e la logica multi-device/fallback di un'app solo SYCL.
- Il benchmark è spostato in `benchmarks/`; eliminati i runner superati (prompt, pipeline con override del contesto che non aveva effetto) e i test che controllavano stringhe nel sorgente.
- CI su Python 3.12 e 3.14.

## [Unreleased] — 2026-08-25

### Architettura e affidabilità

- La UI desktop è ora basata su PySide6/Qt WebEngine con frontend locale HTML/CSS/JavaScript e un solo `WebBridge` QWebChannel.
- La policy del benchmark real-world è esplicita e non modifica più moduli importati tramite monkey-patching.
- `AppController` possiede lifecycle modello, probing hardware asincrono e coordinamento delle operazioni; `OutputWorkflow` possiede risultato OCR canonico e persistenza.
- Il frontend usa hook espliciti invece di monkey-patching di funzioni globali e non reinvia più il testo OCR visualizzato a Python come fonte di persistenza.
- I salvataggi manuali sono asincroni rispetto al thread Qt; log rotation e tail bounded impediscono crescita non limitata del costo di polling.
- `WebEngine` blocca la navigazione remota interna e delega HTTP/HTTPS al browser di sistema.
- Gli input immagine transitori della clipboard sono posseduti da `InputStaging` in una directory XDG cache per sessione e rimossi deterministicamente allo shutdown.

### UX e accessibilità

- Immagini e PDF locali possono essere trascinati nella finestra: Qt acquisisce solo URL file locali, `WebBridge` applica la validazione canonica e il frontend riceve esclusivamente path già validati.
- `Ctrl+V` incolla un'immagine dagli appunti come input OCR locale; l'incolla testuale nei campi editabili resta invariato.
- Drag & drop e clipboard condividono le stesse transizioni di selezione nel modulo `input_ui.js`, evitando percorsi UI divergenti.
- È possibile rimuovere singoli documenti dalla coda batch prima dell'avvio senza introdurre nuovo stato canonico o API backend.
- Aggiunte scorciatoie `Ctrl+O`, `Ctrl+Enter` e `Ctrl+Shift+C`, delegate ai controlli esistenti e accompagnate da `aria-keyshortcuts`/tooltip.
- Le operazioni OCR, batch e model lifecycle espongono `aria-busy`; i progressbar pubblicano un `aria-valuetext` significativo.
- Gli errori operativi urgenti usano alert assertivi e gestione del focus con ripristino alla chiusura, mentre gli avvisi informativi restano polite e non intrusivi.
- Gli stati accessibili sono coperti da test reali Qt WebEngine, inclusi focus, ruoli live, busy state e testo di avanzamento.

### Bug corretti

- Il lifecycle asincrono del modello rilascia ora l'ownership del worker prima di pubblicare `idle`, eliminando la race che poteva rifiutare un reload immediato dopo unload/load completato.
- Completato il forwarding EventBus -> Qt per gli eventi di completamento/fallimento di model lifecycle, hardware e operazioni accodate, evitando UI stale dopo eventi core corretti.
- Il salvataggio PDF multipagina effettua rollback dei file pubblicati dalla stessa richiesta se una pagina successiva fallisce.
- `ProcessManager` pubblica `batch_started` prima di rendere eseguibile il worker, eliminando la race con `batch_task_completed` e lo snapshot delle opzioni di output.
- `Settings.save()` pubblica ora il JSON con sostituzione atomica, preservando l'ultima configurazione valida in caso di errore durante la scrittura.
- L'inizializzazione startup resta retryable se il worker di caricamento modello non riesce ad avviarsi al primo tentativo.

### Benchmark e test

- Aggiunto il protocollo real-world benchmark v2 con corpus FACILE/MEDIO/DIFFICILE, scoring separato MAIUSCOLO/SCRIPT/CORSIVO, quality gates, Stage A e Stage B beam search.
- Rafforzati i test deterministici per concorrenza, cancellation, process lifecycle, output atomico, WebEngine e failure path.
- La validazione canonica è `python -m compileall -q main.py config core ui tests` seguita da `python -m pytest`.

### Installazione e manutenzione

- `install.sh` richiede Python 3.12+, verifica import Python/Qt critici e mantiene il runtime `llama-server` SYCL pinato a una revisione nota.
- Aggiunti `README.md`, strategic milestone reviews persistenti e log rotation.
- Le dipendenze Python runtime mantengono minimi testati e limiti di major version; le dipendenze di test sono separate in `requirements-dev.txt`, senza introdurre `pyproject.toml` o lockfile.

## [1.0.1] — 2026-07-03 — Pulizia e bug fix

### Bug critici corretti

- **`BatchTab._on_batch`**: invocava `self._controller.start_model_loading(...)`
  che non esiste su `AppController` (esiste solo su `EventBridge`). Ora mostra
  un messaggio all'utente e rifiuta di avviare il batch finché il modello
  non è pronto, evitando un `AttributeError` in produzione.
- **`BatchTab._on_stop`**: accedeva all'attributo privato `pm._active_job_id`
  e passava una stringa vuota a `cancel_batch("")` che è una no-op, quindi
  il pulsante "Ferma" del batch non funzionava mai. Ora usa il nuovo metodo
  pubblico `AppController.cancel_active_batch()`.
- **`OCREngine.initialize`**: leggeva i campi privati
  `_gpu_layers` e `_gpu_backend` di `LlamaServerBackend`, rompendo
  l'incapsulamento. Aggiunte le property pubbliche `gpu_layers` e
  `gpu_backend` e aggiornato il codice chiamante.
- **`MainWindow._connect_bridge`**: il segnale `model_load_progress`
  era collegato a `OCRTab.update_status` (che mappa *stati* in colori)
  tramite un `hasattr`/`lambda` inutile, quindi i messaggi di progresso
  ("Scaricamento GLM-OCR-Q8_0.gguf…") non venivano mai mostrati
  all'utente. Aggiunto il metodo `show_progress_message` su `OCRTab`
  e `BatchTab` e il relativo handler su `MainWindow`.
- **`ProcessManager._process_task`**: usava `self._jobs.get(job_id, BatchOCRJob())`
  come fallback, producendo conteggi `0/0` se il job fosse stato cancellato
  tra il controllo e l'emit. Sostituito con una guardia esplicita.
- **`LlamaServerBackend._check_server_alive`**: dopo un crash non
  azzerava `_initialized`, lasciando il backend in uno stato
  inconsistente. Ora resetta correttamente il flag.
- **`ImagePreprocessor._enhance_contrast`**: ricalcolava la luminanza
  due volte (`gray` e poi `luminance = self._to_grayscale(result)` su una
  copia identica dell'input). Semplificato il flusso.
- **`ocr_single_image`** (llama_ocr_api): non applicava la pipeline di
  pre-elaborazione, dando risultati inconsistenti fra immagini singole
  e pagine PDF. Ora condivide lo stesso `_preprocessor` singleton.
- **`OCRTab._on_start`**: chiamava `update_settings(default_device=…)`
  salvando il device senza triggerare il caricamento del modello
  corrispondente. Ora il cambio device avviene esclusivamente tramite
  `_on_device_changed → controller.switch_device`.
- **`OCREngine.initialize`**: confrontava la stringa `"llama-cpp-sycl"`
  hardcodata invece di usare `BACKEND_LLAMA_CPP_SYCL`.
- **`main_window.py`**: il nuovo slot `_on_model_load_progress` era
  decorato con `@Slot(str)` ma `Slot` non era importato → `NameError`
  a runtime. Aggiunto l'import.
- **`main.py`**: il signal handler SIGINT non veniva mai invocato
  durante il loop Qt perché Python non riprende il controllo finché
  il loop non torna al C++. Aggiunto un `QTimer` di wakeup a 50ms che
  permette la consegna del segnale.

### Pulizia e refactoring

- **EventBus**: semplificata la struttura. Rimosso il pattern
  `_initialized` + `__new__` + `__init__` + `_get_instance` + `_do_*`
  duplicato. Ora `__new__` crea il singleton in modo atomico e i
  metodi pubblici `subscribe/emit/unsubscribe/reset` delegano
  direttamente all'istanza.
- **Helper UI condivisi**: estratto il mapping `status_to_indicator_state`
  (prima duplicato in `ocr_tab_helpers` e `batch_tab_helpers`) nel
  nuovo modulo `ui/widgets/_status_helpers.py`.
- **Import morti rimossi** in: `config/settings.py`, `core/ocr_engine.py`,
  `core/process_manager.py`, `core/image_preprocessor.py`,
  `core/llama_backend.py`, `core/app_controller.py`, `ui/main_window.py`,
  `ui/widgets/ocr_tab_helpers.py`, `ui/widgets/batch_tab.py`,
  `ui/widgets/config_panel.py`, `ui/widgets/status_indicator.py`
  (rimossi `QPropertyAnimation` e `Property`).
- **`install.sh`**: sostituiti i caratteri Unicode non ASCII
  (`╔╗╚╝║═──⚠✓ℹ`) con equivalenti ASCII (`+|=-!OK i`) per evitare
  problemi in bash con locale non UTF-8.
- **`PKGBUILD`**:
  - Sostituita la variabile `$git_url` non definita con uno
    `source=("git+https://github.com/glm-ocr/glm-ocr.git")` esplicito.
  - Aggiornate le `depends`: rimosso `ffmpeg` (non usato), aggiunti
    `python-pyside6`, `python-pillow`, `python-numpy`, `python-pymupdf`,
    `python-huggingface-hub`, `llama.cpp`.
  - Aggiornate le `makedepends`: aggiunto `cmake` e `gcc`.
  - Aggiunte `optdepends` per il supporto SYCL (intel-oneapi-basekit,
    level-zero-loader, level-zero-headers, intel-compute-runtime).
  - Corretto `pkgdesc` (prima citava GPU/NPU Intel genericamente,
    ora specifica llama.cpp + SYCL).

### Nuovi test

- `tests/test_core/test_process_manager.py` (4 test): verifica
  `cancel_active_batch`, `active_job_id`, `submit_batch`, `cancel_batch`.
- `tests/test_core/test_image_preprocessor.py` (5 test): verifica
  `enhance`, `binarize`, `_normalize_histogram`, `_to_grayscale`.

### Nuove API pubbliche

- `ProcessManager.cancel_active_batch()`: annulla il job attivo.
- `ProcessManager.active_job_id` (property): ID del job in esecuzione.
- `AppController.cancel_active_batch()`: delega al ProcessManager.
- `LlamaServerBackend.gpu_layers` (property): layer offloadati su GPU.
- `LlamaServerBackend.gpu_backend` (property): backend GPU attivo.
- `OCRTab.show_progress_message(msg)`: mostra messaggi informativi.
- `BatchTab.show_progress_message(msg)`: mostra messaggi informativi.

### Compatibilità

Tutti i test esistenti passano (10/10). Aggiunti 9 nuovi test (19/19 totali).
