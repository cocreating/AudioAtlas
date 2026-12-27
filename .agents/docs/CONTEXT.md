# Contexto del proyecto

Actualizado: 27 de diciembre de 2026.

## Producto y alcance

Audio Atlas es una aplicación de escritorio local para catalogar, buscar, escuchar, etiquetar y reunir audios para composición y trabajo con Ableton Live. Indexa archivos donde están y guarda organización virtual en su catálogo. No mueve ni modifica originales.

La implementación actual es el incremento 07 (validado localmente por el usuario): vertical ejecutable con waveform, loop A/B, fades cortos de 5 ms, downmix multicanal (3–16 ch → estéreo), selector de salida de audio, colecciones, consultas guardadas, valoraciones, bandeja de sesión persistente, exportación con verificación de espacio libre/progreso/cancelación, arrastre nativo macOS por IDs autorizados (`drag 2.1.0`), duplicados exactos reconciliados, respaldo/restauración (v2–v4), gestión de fuentes/exclusiones/`volume_uuid`, cola persistente de escaneo y benchmark aislado de 100.000 registros (`bench_phase1`). Para cerrar distribución de Fase 1 restan watcher de archivos, estrategia FFmpeg/ffprobe, SBOM/licencias, firma/notarización y validación en Mac limpio.

## Preferencias y decisiones vigentes

- Tauri 2 y Rust; SvelteKit 2 + Svelte 5 + TypeScript con adapter-static y SPA sin SSR.
- La propuesta del proyecto elige Svelte para esta interfaz. No introducir React ni frameworks CSS. Estilos propios en CSS nativo.
- macOS Apple Silicon como primer objetivo. Se compiló y probó en macOS 26.7.3 arm64. macOS 13 es sólo el mínimo configurado; no se ha validado allí ni en Intel/Windows.
- SQLite bundled con WAL, FTS5 y migraciones secuenciales transaccionales (v1–v4). El catálogo reside en el directorio de datos de la aplicación.
- Preescucha provisional: Rodio 0.21.1 y Symphonia 0.5.5, fijados mediante Cargo.lock. Lectura streaming en worker mediante FIFO fijo ringbuf 0.4.8 de 16.384 frames; el frontend recibe estado y picos de waveform, no PCM. Admite de 1 a 16 canales (con downmix determinista a estéreo a partir de 3 canales), fades lineales de 5 ms y selección de salida vía `rodio::cpal`.
- FFmpeg/ffprobe empaquetados siguen pendientes. El decoder Rust permite probar la vertical; no supone que se haya cerrado o sustituido el requisito de distribución de la propuesta.
- Sin cuenta, servicios cloud, telemetría ni contenido web remoto. Vite sólo sirve durante el desarrollo; la aplicación empaquetada no levanta un servidor HTTP.

## Mapa del código

| Ruta | Responsabilidad |
|---|---|
| `src/routes/+page.svelte` | Biblioteca, búsqueda, inspector, bandeja y reproductor |
| `src/lib/Audition.svelte` | Waveform real, seek, generación/cancelación y loop A/B |
| `src/lib/api.ts` | Contrato IPC y tipos del frontend |
| `src/app.css` | Diseño propio, oscuro y adaptable |
| `src-tauri/src/lib.rs` | Arranque, registro de comandos y estado |
| `src-tauri/src/commands.rs` | IPC, arrastre nativo macOS (`drag_files`), diálogos y coordinación de tareas |
| `src-tauri/src/catalog.rs` | Persistencia, escaneo con exclusiones/`volume_uuid`, consultas, colecciones, duplicados, trabajos, bandeja, exportación con progreso/espacio y pruebas |
| `src-tauri/src/jobs.rs` | Coordinador de hilo único sobre la cola persistente `jobs` |
| `src-tauri/src/playback.rs` | Motor nativo con `FadeSource`, selección de dispositivo y canal de mensajes |
| `src-tauri/src/audio_stream.rs` | Decoder dedicado, downmix multicanal (3–16 ch → estéreo), FIFO fijo y repetición A/B |
| `src-tauri/src/waveform.rs` | Envolvente multinivel acotada, hash y caché regenerable |
| `src-tauri/examples/bench_phase1.rs` | Benchmark aislado de 100.000 registros SQLite/FTS5 y prefill WAV 180 s |
| `src-tauri/examples/verify_codecs.rs` | Compatibilidad básica del corpus de siete formatos |
| `src-tauri/migrations/001_catalog.sql` | roots, files, annotations, FTS y exports |
| `src-tauri/migrations/002_phase1.sql` | colecciones, consultas guardadas, valoraciones, exclusiones y hashes |
| `src-tauri/migrations/003_jobs.sql` | cola persistente de escaneo (`jobs`) |
| `src-tauri/migrations/004_tray.sql` | bandeja de sesión persistente (`tray_items`) |
| `src-tauri/examples/verify_vertical.rs` | Comprobación aislada del catálogo y salida de audio |
| `scripts/create-fixtures.py` | Generación reproducible de audios propios para pruebas |

## Invariantes que deben conservarse

- Fuentes autorizadas mediante diálogo nativo. Los comandos trabajan con IDs y validan la ruta canónica dentro de su raíz.
- No seguir enlaces simbólicos durante el escaneo ni aceptar raíces solapadas. Se omiten entradas ocultas y placeholders macOS UF_DATALESS; otros proveedores cloud aún no están validados.
- Un volumen desconectado conserva registros y anotaciones. No confundir falta de acceso con autorización para borrar datos.
- Anotaciones sólo en SQLite. No escribir en audio, archivos .asd o .als.
- Exportar copias originales a una carpeta duradera elegida por el usuario; temporales propios, verificación SHA-256 y publicación sin sobrescritura. Los errores de lote pueden dejar copias parciales verificadas y un informe.
- No fingir BPM, tonalidad, similitud ni arrastre nativo. La forma de onda está implementada bajo demanda. La columna Formato usa la extensión y el inspector muestra además el códec detectado.
- El reescaneo invalida vínculos de hash al cambiar o desaparecer el archivo. Reanalizar descarta los vínculos obsoletos; para calcular el hash nuevo hace falta reescanear la fuente.
- El respaldo SQLite contiene organización y rutas, no audios. La restauración se prepara en un archivo pendiente y se aplica al siguiente arranque tras guardar copia de recuperación del catálogo anterior. No probar el flujo destructivo con el catálogo principal del usuario.
- No declarar una prueba silenciosa como escucha validada, ni un bundle local como distribución notarizada.

## Desarrollo y comprobaciones

Entorno usado: Node 26.12.1, npm 11.20.0, Rust/Cargo 1.95 y Command Line Tools de Xcode.

```sh
npm ci
npm run desktop
npm run check
npm run build
npm run test:native
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run fixtures
cargo run --manifest-path src-tauri/Cargo.toml --example verify_vertical -- test-fixtures/sonidos --audio
npm run tauri -- build --debug --bundles app
```

`--audio` abre la salida real a volumen cero. La prueba usa un catálogo temporal. `npm run dev` muestra sólo la interfaz web; no tiene operaciones de escritorio. `npm run format` aplica Prettier y rustfmt.

Aplicación generada: `src-tauri/target/debug/bundle/macos/Audio Atlas.app`.
Catálogo del usuario: `~/Library/Application Support/studio.audioatlas.desktop/catalog.sqlite`.

SQLite usa WAL: no respaldar sólo el archivo principal mientras la app está abierta. No borrar ni reinicializar el catálogo del usuario para probar código. Usar fixtures y catálogos temporales. No interrumpir su sesión nativa si está interactuando con la aplicación. Para revisión visual se usó una app separada con identificador `studio.audioatlas.qa` y config local ignorada `artifacts/tauri-qa.json`; nunca reutilizar ese identificador al compilar el bundle normal. El corpus opcional se genera con `python3 scripts/create-codec-fixtures.py` (requiere FFmpeg sólo en desarrollo) y se prueba con `cargo run --manifest-path src-tauri/Cargo.toml --example verify_codecs -- test-fixtures/codecs`.

## Control de versiones

Repositorio Git local inicializado en `main`. Repositorio remoto configurado en `origin` (https://github.com/cocreating/AudioAtlas).

Versionar código, documentación, migraciones, iconos y los dos lockfiles. Excluir dependencias instaladas, builds, target, esquemas generados, fixtures de audio regenerables, artefactos locales, logs, variables privadas y bases de datos. El generador de fixtures sí se versiona.
