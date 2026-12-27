# Estado del desarrollo · 27 de diciembre de 2026

## Entrega actual

Incremento 07: arrastre nativo de archivos en macOS hacia Ableton Live y Finder (`drag 2.1.0` en modo copia desde comandos Rust validados por ID), bandeja de sesión persistente en SQLite (migración v4), comprobación previa de espacio libre + progreso y cancelación cooperativa en exportación, downmix multicanal (3–16 canales → estéreo) en preescucha, identidad de volumen `volume_uuid` en macOS y benchmark reproducible de 100.000 registros y latencia WAV (`bench_phase1`). **Validación local interactiva preliminar del usuario completada sobre el bundle macOS del incremento 07; quedan pendientes el empaquetado de distribución (FFmpeg/ffprobe, SBOM, firma/notarización), watcher de archivos y prueba en un Mac limpio.**

| Función                                                       | Estado                                                                                                                                                                              |
| ------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Tauri 2 + SvelteKit + TypeScript + CSS nativo                 | Implementado y compilado                                                                                                                                                            |
| Diálogo de carpetas, escaneo recursivo, catálogo SQLite       | Implementado; carpeta real observada en UI con 2.341 registros                                                                                                                      |
| Persistencia, metadatos y FTS5                                | Verificado con fixtures WAV y reapertura de base de datos                                                                                                                           |
| Favoritos, etiquetas y notas                                  | Implementado y verificado en backend y UI                                                                                                                                           |
| Búsqueda, fuente, favorito y formato                          | Implementado; cursor de 100 elementos y debounce                                                                                                                                    |
| Preescucha nativa, pausa, seek, volumen                       | Motor verificado con salida real a volumen cero                                                                                                                                     |
| Navegación anterior/siguiente y atajos locales                | Implementado; revisión manual exhaustiva pendiente                                                                                                                                  |
| Exportación de copias y manifiesto SHA-256                    | Verificado con fixtures; comprueba espacio libre (`statvfs` + margen 16 MiB), emite progreso y permite cancelación cooperativa                                                      |
| Fuentes offline, errores de decoder y rutas Unicode           | Pruebas automatizadas satisfactorias                                                                                                                                                |
| Mostrar en Finder                                             | Implementado; validación de la acción manual pendiente                                                                                                                              |
| Empaquetado macOS                                             | Bundle debug local generado, sin Developer ID ni notarización                                                                                                                       |
| Reinicio completo de UI y recuperación de anotaciones         | Reapertura de SQLite probada (incluyendo bandeja de sesión persistente en v4); ciclo manual de cierre/arranque verificado                                                           |
| FFmpeg/ffprobe distribuidos                                   | Pendiente; decoder provisional Rust autocontenido                                                                                                                                   |
| Forma de onda real, caché regenerable y cancelación           | Implementado; picos, invalidación y límites probados; UI nativa revisada                                                                                                            |
| Loop A/B y decoder separado de la salida                      | Implementado; repetición, seek en pausa y activación tras EOF verificados                                                                                                           |
| Fades, dispositivo de salida y recuperación                   | Implementado: fades lineales de 5 ms, downmix 3–16 ch → estéreo y selector de salida vía `rodio::cpal`; probado en sesión local del usuario                                         |
| Watcher, exclusiones, retirar fuentes y volumen UUID          | Exclusiones glob, retirada segura de fuentes e identidad `volume_uuid` en macOS (`getattrlist`) implementadas y probadas; watcher pendiente                                         |
| Cola persistente, pausa real, reintentos, timeout del decoder | Cola persistente (`jobs`, migración v3) con pausa cooperativa, cancelación, reintentos acotados y recuperación `running → interrupted` implementados; timeout del decoder pendiente |
| Colecciones, consultas guardadas, rating                      | Implementado en backend (migración v2–v4) y UI (sidebar, toolbar, tabla e inspector); verificado en pruebas automáticas y sesión local                                              |
| Duplicados exactos                                            | Implementado; cambio, desaparición, reaparición y reanálisis verificados con prueba de regresión                                                                                    |
| Backup/restauración consistente                               | Implementado con SQLite backup/restore; acepta respaldos v2, v3 y v4 (migrando automáticamente a v4); probado con catálogos temporales                                              |
| Arrastre nativo a Ableton Live                                | Implementado en macOS (`drag 2.1.0`, `DragMode::Copy`, rutas validadas por ID en Rust) desde filas, inspector y lote de bandeja; probado en sesión local del usuario                |
| Benchmarks de 100.000 registros y p95                         | Ejecutado `bench_phase1` (`--release`): 100.000 registros SQLite/FTS5 `p95 = 88,42 ms` (`< 200 ms`) y prefill WAV 180 s `p95 = 0,06 ms` (`< 300 ms`); ver notas metodológicas abajo |

## Pruebas ejecutadas

Hardware/plataforma: macOS 26.7.3 (25G342), arm64. Node 26.12.1, npm 11.20.0, Rust/Cargo 1.95.

- `npm run check`: 0 errores, 0 advertencias.
- `npm run build`: SPA estática generada correctamente.
- `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`: revisión sin advertencias.
- Analizador oficial de Svelte: sin problemas en los componentes revisados; sugerencia opcional sobre `bind:this` conservado para Cmd+F.
- `cargo test --manifest-path src-tauri/Cargo.toml`: 22 pruebas satisfactorias: migración v1 → v2 → v3 → v4; restauración retrocompatible v2 → v4; bandeja persistente, comprobación de espacio libre y cancelación de exportación; identidad `volume_uuid` y protección ante volumen distinto; downmix multicanal (quad 4 ch y 5.1 6 ch → estéreo sin clipping); validación de rutas canónicas y límites en `resolve_drag_paths`; exclusiones glob y retirada segura de fuentes; cola persistente y `JobRunner`; fades lineales estéreo y listado de dispositivos; duplicados exactos y reconciliación; respaldo/restauración con WAL; catálogo, autorización, paginación, loop WAV, seek, FIFO y caché de waveform.
- `cargo run --release --manifest-path src-tauri/Cargo.toml --example bench_phase1`: catálogo temporal aislado con **100.000 registros** + FTS5 + colección sembrados en `0,96 s`. 200 consultas calientes (8 patrones combinando FTS5, filtros estructurados, colección y paginación por cursor): `min = 41,49 ms`, `p50 = 69,11 ms`, `p95 = 88,42 ms`, `p99 = 88,76 ms`, `max = 89,00 ms` (objetivo inicial `p95 < 200 ms`). 30 aperturas de preescucha (`BufferedAudio::open` + primer sample en 0 s y seek a 90 s) sobre WAV estéreo real de 180 s (`31,75 MB`, PCM 16-bit 44,1 kHz): `min = 0,04 ms`, `p50 = 0,05 ms`, `p95 = 0,06 ms`, `p99 = 0,07 ms`, `max = 0,07 ms` (objetivo inicial `p95 < 300 ms`). Nota metodológica: las 100.000 filas usan metadatos sintéticos para medir el índice SQLite/FTS5 (no escaneo masivo de disco/códecs), y el prefill WAV excluye el tiempo de despertar en frío del hardware CoreAudio.
- `cargo run --manifest-path src-tauri/Cargo.toml --example verify_vertical -- test-fixtures/sonidos --audio`: 7 archivos, incluido uno corrupto, anotaciones recuperadas tras reapertura, SHA-256 idéntico antes/después de exportar. Audio nativo iniciado, seek observado a 60,15 s, pausa/reanudación/detención correctos. Waveform de 7.938.000 frames con seis niveles y reutilización de caché. Loop nativo repetido, rechazo de fileId antiguo, seek pausado y desactivación correctos. Volumen cero: no valida calidad audible ni latencia.
- `cargo run --manifest-path src-tauri/Cargo.toml --example verify_codecs -- test-fixtures/codecs`: verificado en el incremento 02 (no reejecutado en esta entrega); las siete muestras WAV/AIFF/FLAC/MP3/M4A/AAC/OGG pasaron waveform, apertura, seek e inicio de loop.
- `npm run tauri -- build --debug --bundles app`: bundle arm64 actualizado (41,80 MiB).
- Sesión interactiva local del usuario sobre `Audio Atlas.app` (incremento 07, esquema v4): arranque sobre catálogo migrado y flujos probados confirmados como correctos por el usuario.
- Auditoría npm de dependencias de ejecución: sin vulnerabilidades informadas (verificado en incremento anterior).

Las pruebas automáticas usan catálogos temporales y archivos propios. La restauración destructiva no se ha ejecutado sobre el catálogo real del usuario (verificada con catálogos temporales), y aún no se ha validado el paquete en un Mac limpio sin herramientas de desarrollo.

Los hashes se invalidan al reescanear un archivo modificado o desaparecido. Reanalizar descarta vínculos cuyo archivo ya no coincide con el catálogo; requiere reescaneo de la fuente para registrar la nueva versión del archivo.

## Próximo incremento

1. Añadir watcher incremental del sistema de archivos (`notify` / FSEvents) con reconciliación sobre la cola persistente `jobs`.
2. Resolver timeout cooperativo/aislado del decoder y cerrar la decisión de empaquetado de FFmpeg/ffprobe por arquitectura.
3. Preparar distribución macOS: inventario transitivo de licencias (SBOM), firma Developer ID/notarización y prueba en un Mac limpio; valorar inicio de Fase 2 (BPM/tonalidad verificables y regiones persistentes).
