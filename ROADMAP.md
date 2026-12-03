# GLM OCR — Roadmap

Lavori aperti sulla versione Rust. La roadmap delle versioni Python è in `docs/archive/`.

## Qualità OCR

- [ ] Eseguire su hardware il benchmark canonico (facile, medio, difficile) prima di cambiare prompt, pipeline o parametri del server.
- [ ] Aggiungere modalità Tabella o Formula solo se il benchmark le giustifica.
- [ ] Le pagine bianche restituiscono un blocco Markdown vuoto e richiedono circa 55 s: valutare di riconoscerle prima dell'inferenza.

## Interfaccia

- [ ] Drag & drop su Wayland, quando `winit` lo supporterà.

## Memoria

- [ ] Misurare il consumo con il contesto di default di llama.cpp e valutare un limite predefinito (16384 token ha lasciato oltre 6 GB liberi su 15).

## Download dei modelli

- [ ] Riprendere un download interrotto.

## Dipendenze

- [ ] `rustybuzz`, `ttf-parser`, `zvariant*`, `zbus_names` (non mantenute) e `lru` (RUSTSEC-2026-0253) arrivano da iced e zbus: aggiornare quando lo fa upstream.
