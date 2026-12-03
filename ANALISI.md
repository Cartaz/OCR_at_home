# ANALISI — GLM OCR 2.0.0 Rust (audit completo, 2026-12-03)

> Commit analizzato: `52a7f83`. Solo analisi: l'unico file modificato è questo report. Sostituisce l'audit del 2026-11-20 sulla versione Python, che resta in git.
> Prove: **[ESEGUITO]** riprodotto o misurato · **[CODICE]** verificato leggendo il codice · **[SOSPETTO]** ipotesi non dimostrata.

> **Stato (2.0.1, 2026-12-03):** il piano è stato eseguito per intero. Restano aperti solo i punti elencati in `ROADMAP.md` e i residui locali di B11, non cancellati. Note: A3, il contesto di default resta quello di llama.cpp; A5, su Wayland è stato tolto il suggerimento; B8, effetto confermato ("1,356,80" al posto di "1.356,80") e corretto; M11, gli avvisi residui dipendono da iced e zbus.

## Riassunto in 5 righe

1. Il progetto **va tenuto e sistemato, non riscritto**: l'architettura a 4 crate è sana, build/clippy/fmt/test passano e l'OCR reale su GPU SYCL funziona.
2. I problemi gravi sono cinque, tutti circoscritti: **crash con certi nomi di file accentati**, **blocco infinito su PDF malformati**, **due istanze contemporanee che esauriscono la RAM**, **testo troncato senza avviso** e **drag & drop che non può funzionare su Wayland**.
3. Le immagini vengono caricate in modo fragile: trasparenza resa nera (OCR sbagliato senza errori), estensione errata rifiutata, TIFF multipagina letti solo alla prima pagina.
4. I test sono passati da 209 (Python) a **24**: la UI e il ciclo di vita di `llama-server` non ne hanno nessuno. Nessuno dei bug gravi era coperto.
5. Restano un `PKGBUILD` che **non compila**, `ROADMAP`/`STRATEGIC_REVIEW` fermi alla versione Python e un po' di codice morto. Nessun segreto in git e nessuna vulnerabilità nelle dipendenze (solo avvisi).

---

## 1. Il progetto in breve

| Voce | Dettaglio |
|---|---|
| Scopo | OCR desktop locale (immagini, PDF, batch, clipboard) con GLM-OCR GGUF servito da un `llama-server` SYCL (GPU Intel). |
| Stack | Rust edition 2024, iced 0.14 + tiny-skia, reqwest/tokio, Poppler CLI, crate condivise `rust-suite-common` (pin su git rev). |
| Struttura | `ocr-core` (dominio), `ocr-image` (immagini/PDF), `ocr-runtime` (llama-server, modelli, HTTP), `ocr-ui` (iced). ~10.600 righe Rust (test compresi). |
| Avvio | `./install.sh`, poi `glm-ocr`. |

### Cosa ho provato [ESEGUITO]

| Prova | Esito |
|---|---|
| `cargo fmt --check` · `clippy --workspace --all-targets --locked -D warnings` | ✅ puliti |
| `cargo test --workspace --locked` | ✅ 24 passati (11 core, 5 image, 5 runtime, 3 integrazione, **0 UI**) |
| `cargo build --release --locked --bin glm-ocr` | ✅ 14,7 MB |
| CI GitHub su `main` | ✅ verde |
| Avvio reale su Wayland, config isolata | ✅ "UI pronta", SIGTERM ricevuto. Chiusura completa **non** verificata (vedi sotto) |
| OCR reale via `LlamaServerBackend`, contesto 16384 | ✅ testo corretto. Avvio server 40,7 s la prima volta, 6,6 s la seconda; `shutdown` pulito |
| Pagina A4 bianca a 150 DPI | ⚠️ 56 s, e restituisce `` ```markdown ``` `` invece di testo vuoto |
| Due istanze insieme, contesto di default | ❌ **OOM di sistema** (A3) |
| `makepkg` con il `PKGBUILD` (in una cartella temporanea) | ❌ errore di link (M5) |
| `cargo audit` (502 crate) | ✅ 0 vulnerabilità · ⚠️ 9 avvisi (M11) |
| `cargo machete` | ⚠️ 4 dipendenze inutilizzate (B2) |
| Segreti nella storia git (191 commit) | ✅ nessuno |
| `bash -n install.sh PKGBUILD` | ✅ |

> **Incidente durante l'audit.** Il test a due istanze ha esaurito la memoria: alle 18:45:56 il kernel ha ucciso un `llama-server` e systemd ha chiuso lo scope di questo agente T3. Subito prima, le mie compilazioni avevano riempito `/tmp` (tmpfs). Ho eliminato i file di build e non sono rimasti processi. Non ho ripetuto il test.

**Non eseguito:** `install.sh` (scrive nella tua installazione e può compilare llama.cpp), i clic nella UI, il download reale dei modelli, il consumo di **una sola** istanza con contesto di default.

---

## 2. Problemi trovati

### Gravità ALTA

**A1. Crash dell'app con nomi di file accentati** [ESEGUITO]
- `crates/ocr-core/src/controller.rs:600`: `&task_id[..task_id.len().min(12)]` taglia per byte. Se il 12° byte cade dentro un carattere non ASCII, panic. Riprodotto con `scansione12è.png`: `end byte index 12 is not a char boundary`.
- In release `panic = "abort"` (`Cargo.toml`): muore tutta l'app e il server con lei.
- **Correzione:** nome thread fisso (`"ocr-worker"`) e test con nomi Unicode.

**A2. Un PDF malformato blocca l'OCR per sempre** [ESEGUITO]
- `crates/ocr-image/src/pdf.rs:146-154`: legge tutto `stdout` e solo dopo `stderr`. Oltre ~64 KB di errori `pdftoppm` si ferma in scrittura e l'app in lettura. Un PDF da 5.000 operatori invalidi (251 KB di stderr) resta fermo oltre 20 s; `pdftoppm` da solo impiega 0,06 s. Nel batch la coda si ferma finché non si annulla.
- Anche `inspect_pdf` (`pdf.rs:22`) usa `output()` senza timeout né annullamento, e può bloccare la chiusura [CODICE].
- **Correzione:** leggere stderr in un thread (o `-q` + stderr limitato), aggiungere timeout e annullamento a entrambi i comandi.

**A3. Nessun blocco di istanza unica: due avvii esauriscono la RAM** [ESEGUITO]
- `crates/ocr-ui/src/main.rs:17`: nessun controllo. Chiudere la finestra lascia l'app nel tray (`app.rs:528`), quindi riaprirla dal menu avvia **una seconda app con un secondo `llama-server`**. Con 15 GB di RAM: `gpu_active` 11,4 GB, OOM globale.
- Le due istanze condividono anche settings e log.
- **Correzione:** `suite_platform::FileLock` (già dipendenza di `ocr-ui`, oggi inutilizzata) e, alla seconda apertura, riportare in primo piano la prima (D-Bus).
- Aggravante: il contesto di default è quello massimo del modello (`settings.rs:46`, `llama_context_size: 0`). Che una sola istanza possa saturare la memoria è [SOSPETTO]; con 16384 non sono mai sceso sotto 6,6 GB disponibili. Valutare un default 16384.

**A4. Testo troncato senza avviso** [ESEGUITO]
- `crates/ocr-runtime/src/llama_ocr_api.rs:224-237`: `finish_reason` non viene letto. Una risposta con `"length"` (limite `LLAMA_MAX_TOKENS` = 4096, o contesto piccolo) torna come successo. Pagine dense o tabelle perdono la coda e l'utente salva un risultato incompleto.
- Con contesto 4096 (proposto nelle impostazioni, `app.rs:1904`) una pagina A4 da ~2.800 token di prompt lascia ~1.300 token di testo.
- **Correzione:** propagare `truncated` fino alla UI (avviso e marcatura nel batch), togliere o segnalare l'opzione 4096.

**A5. Drag & drop rotto** [CODICE]
- **Su Wayland, piattaforma principale, non può funzionare**: winit 0.30.13 emette `DroppedFile` solo nel backend X11 (`x11/event_processor.rs:547`), il backend Wayland non lo implementa. La UI però invita a trascinare i file (`views.rs:461`, `:655`) e il CHANGELOG 2.0.0 lo dichiara. Regressione rispetto alla versione QML.
- **Su X11** arriva un evento per file (`app.rs:463`) e ogni evento sostituisce la selezione (`app.rs:1495`): trascinando più file ne resta solo l'ultimo.
- **Correzione:** accumulare i drop ravvicinati; per Wayland togliere i suggerimenti finché winit non lo supporta, o provare XWayland.

### Gravità MEDIA

**M1. PNG trasparenti letti come neri** [ESEGUITO] — `crates/ocr-image/src/image_utils.rs:49`: `into_rgb8()` scarta l'alfa. Testo nero su trasparente nero: l'OCR reale ha restituito `"d."` invece di due righe, senza errori. Tocca anche gli screenshot incollati. *Correzione:* comporre su bianco.

**M2. Formato deciso dall'estensione** [ESEGUITO] — `image_utils.rs:45`: un PNG chiamato `.jpg` viene rifiutato (la versione Python, con PIL, guardava il contenuto). *Correzione:* `ImageReader::with_guessed_format()`.

**M3. TIFF multipagina e GIF: solo il primo fotogramma** [CODICE] — `image_utils.rs:45`. Le scansioni multipagina in TIFF perdono le altre pagine senza avviso. *Correzione:* leggere tutte le pagine o almeno avvisare. L'orientamento EXIF è ignorato (confermato), ma nel mio test il modello ha letto comunque il testo ruotato: priorità bassa.

**M4. Il traffico verso `127.0.0.1` passa dal proxy di sistema** [ESEGUITO] — `llama_ocr_api.rs:149`, `llama_backend.rs:123`: manca `.no_proxy()`. Con `http_proxy` impostato, il proxy ha ricevuto la richiesta con il documento: OCR rotto e documenti che escono dal PC. Oggi non hai un proxy configurato. *Correzione:* `.no_proxy()` sui client locali, non su quello dei modelli.

**M5. Il `PKGBUILD` non compila** [ESEGUITO] — `PKGBUILD:25`: `undefined reference to ring_core_0_17_14__…` (conflitto tipico tra l'LTO di makepkg e `ring`; causa [SOSPETTO], errore certo). *Correzione:* `options=(!lto)` e riprovare, oppure eliminarlo. Inoltre `bash -n` in CI non può accorgersene.

**M6. `install.sh` non verifica la revisione di llama.cpp** [CODICE] — `install.sh:117`: riusa qualunque `llama-server` SYCL funzionante. Cambiare `LLAMA_CPP_COMMIT` non ricompila nulla; il README dice "reuses or compiles the pinned revision". *Correzione:* file `.llama-commit` accanto al binario, da confrontare.

**M7. Ricerca di `llama-server` rischiosa** [CODICE] — `crates/ocr-runtime/src/llama_gpu_detect.rs:70-72`: esegue `./bin/llama-server` o `./.venv/bin/llama-server` dalla **directory corrente**. `:55`: una vecchia copia in `~/.local/share` ha precedenza su quella installata. Il commento `:32-38` non descrive l'ordine reale. *Correzione:* override → accanto all'eseguibile → PATH.

**M8. I `catch_unwind` non servono in release** [CODICE] — `events.rs:199`, `cancellation.rs:72,129`, `process_manager.rs:337`: con `panic = "abort"` non intercettano nulla, ma i commenti promettono isolamento. *Correzione:* scegliere `unwind`, oppure rimuoverli.

**M9. Perdita totale se fallisce una pagina** [CODICE] — `llama_ocr_api.rs:341-373`: un errore a pagina 180 di 200 scarta le 179 già pronte; in singolo restano a video ma non salvabili (`app.rs:1226`), in batch spariscono. *Correzione:* risultato parziale con marcatore d'errore per pagina.

**M10. Salvataggio su chiavette exFAT/FAT impossibile** [CODICE] — `crates/ocr-core/src/output_writer.rs:129`: usa solo `hard_link`, non supportato lì. I file hanno inoltre permessi 600 [ESEGUITO], scomodi su cartelle condivise. *Correzione:* ripiego su `O_CREAT|O_EXCL` e permessi secondo umask.

**M11. Dipendenze non mantenute** [ESEGUITO] — 9 avvisi: `rustybuzz`, `ttf-parser`, `zvariant*`, `zbus_names` non mantenuti, `lru` 0.16.4 unsound (RUSTSEC-2026-0253), `pin-project-lite` 0.2.18 ritirato. Quasi tutti arrivano da iced/zbus. *Correzione:* `cargo update` (9 pacchetti, fra cui rustls e pin-project-lite) e `cargo audit` in CI; il resto dipende da upstream.

**M12. Copertura di test insufficiente** [ESEGUITO] — 0 test su ~4.400 righe di UI. Senza test anche: avvio, crash, retry e stop del server, download, annullamento HTTP, `generation` dell'engine, shutdown. `crates/ocr-runtime/tests/compat.rs:90` dipende dai file nella tua home: in CI non verifica nulla, e malgrado il nome `read_only` può scrivere il marker.

**M13. Messaggi e stati UI errati** [CODICE]
- Dopo un riavvio del server lo stato resta "Avvio llama-server…" (`llama_backend.rs:221`; nessun evento lo ripristina).
- `app.rs:612,735`: la selezione da dialogo non ricontrolla `is_idle`; se nel frattempo parte un OCR, la coda cambia a metà lavoro.
- Batch con un solo errore: il riepilogo dei file salvati non appare (`output_workflow.rs:133`).
- Annullare proprio alla fine del caricamento lascia il server acceso mentre la UI dice "annullato" (`controller.rs:337-349`).

**M14. Documentazione superata** [CODICE] — `ROADMAP.md` e `STRATEGIC_REVIEW.md` descrivono WebEngine, QML e Python. 29 commenti nel codice citano `.py`/`.qml` eliminati. Manca il file `LICENSE` (Cargo e PKGBUILD dichiarano MIT, GitHub non rileva licenze, repo pubblico).

**M15. Cartella output non localizzata** [ESEGUITO] — `crates/ocr-core/src/constants.rs:59`: `~/Documents` fisso, mentre qui `xdg-user-dir` dà `~/Documenti`. Nella tua home esistono entrambe. *Correzione:* usare XDG per il default, senza cambiare chi ha già un valore salvato.

### Gravità BASSA

- **B1. `MALLOC_ARENA_MAX` impostato in `main` non ha effetto** [ESEGUITO]: 17 arene con e senza; 2 solo se impostato prima dell'avvio (`main.rs:25`). Usare `mallopt` o toglierlo.
- **B2. Codice e dipendenze morti** [ESEGUITO/CODICE]: dipendenze `tracing` (ocr-image), `serde` (ocr-runtime), `ocr-image` e `suite-platform` (ocr-ui; quest'ultima serve per A3). Codice: `APP_DESCRIPTION`, `active_batch_id`, `_assert_display` (`errors.rs:118`), `CancellationToken::wait`, `JobStatus::is_terminal`, prompt `LEGACY/TABLE/FORMULA`, `PreprocessMode::parse/as_str`, parametro `server_path` di `build_command`, blocco `Encrypted:` (`pdf.rs:62-68`), `try_lock` ignorato (`engine.rs:187`). Eventi: `ModelUnloadFailed` mai emesso, `HardwareRefreshFailed` irraggiungibile, `HardwareRefreshStarted` e `BatchOutputSaved` mai mostrati.
- **B3. Duplicazioni** [CODICE]: estensioni in 3 posti (`constants.rs:13`, `app.rs:592,715`), validazione formato in 2, icona SVG in 2, versione scritta a mano in 3 (`constants.rs:8`, `llama_models.rs:171`, `PKGBUILD`).
- **B4. Nome lungo**: sorgenti oltre ~243 byte non si salvano (`output_writer.rs:104`) [ESEGUITO].
- **B5. Percorsi non UTF-8 o con spazi in coda** rifiutati (`app.rs:1793`, `expand_tilde` fa `trim`) [CODICE].
- **B6. Download modelli**: nessuna percentuale, ripresa o timeout di lettura (`llama_models.rs:169`); si scaricano 1,4 GB prima di verificare la GPU (`llama_backend.rs:339-344`) [CODICE].
- **B7. Log senza data** su file che durano mesi (`logging.rs:110`) [CODICE].
- **B8. Riduzione nearest-neighbour** oltre 4096 px rovina il testo piccolo (`preprocessor.rs:102`): effetto reale [SOSPETTO].
- **B9. `view()` clona il testo più volte per fotogramma** (`views.rs:571-604`): lentezza su PDF lunghi [SOSPETTO].
- **B10. Timeout avvio 90 s** contro 40,7 s misurati a freddo (`llama_backend.rs:32`): margine scarso a sistema carico [SOSPETTO].
- **B11. Residui locali ignorati da git**: `.venv` 555 MB, `.cache` 1,2 GB, `target` 6,4 GB, cartelle `benchmarks/ config/ core/ tests/ ui/` con soli `.pyc`. `.cache/llama.cpp` serve solo a ricompilare; branch locale `rust-rewrite` già in `main`.

---

## 3. Piano di pulizia

| Fase | Contenuto | Rischio | Sforzo |
|---|---|---|---|
| **1. Bug gravi** | A1, A2, A3 (lock), A4, con test di regressione | basso | 4–6 h |
| **2. Input e salvataggio** | M1, M2, M3, M4, M10, M15, B4, B5 + test | basso | 4–5 h |
| **3. UI e drag & drop** | A5, M13, riattivazione della finestra esistente (A3) | medio | 4–6 h |
| **4. Pulizia e documentazione** | B1–B3, B7, B11, M14, LICENSE, `cargo update` (M11) | molto basso | 2–3 h |
| **5. Installazione e CI** | M5, M6, M7, `cargo audit` e build pacchetto in CI | medio | 3–4 h |
| **6. Robustezza** | M8, M9, M12 (server finto, download, shutdown, logica UI), B6, B10 | medio-alto | 1–2 giorni |
| **7. Facoltativa** | B8, B9 dopo misure; dividere `app.rs` (2.065 righe) | alto | 1 giorno |

Consiglio: fasi **1 → 2 → 4** subito, poi 3 e 5. La 6 prima della prossima release, la 7 solo se le misure la giustificano.
