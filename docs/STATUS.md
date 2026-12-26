# Estado del desarrollo · 26 de diciembre de 2026

## Entrega actual

Incremento 06: gestión de fuentes (exclusiones glob configurables y retirada segura del catálogo), cola persistente de escaneo (migración v3 con pausa, cancelación, reintentos y recuperación tras cierre inesperado), fades cortos de 5 ms y selección/recuperación de salida de audio vía `rodio::cpal`. **La fase 1 completa sigue en desarrollo.**

| Función                                                       | Estado                                                                                                                                                                              |
| ------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Tauri 2 + SvelteKit + TypeScript + CSS nativo                 | Implementado y compilado                                                                                                                                                            |
| Diálogo de carpetas, escaneo recursivo, catálogo SQLite       | Implementado; carpeta real observada en UI con 2.341 registros                                                                                                                      |
| Persistencia, metadatos y FTS5                                | Verificado con fixtures WAV y reapertura de base de datos                                                                                                                           |
| Favoritos, etiquetas y notas                                  | Implementado y verificado en backend y UI                                                                                                                                           |
| Búsqueda, fuente, favorito y formato                          | Implementado; cursor de 100 elementos y debounce                                                                                                                                    |
| Preescucha nativa, pausa, seek, volumen                       | Motor verificado con salida real a volumen cero                                                                                                                                     |
| Navegación anterior/siguiente y atajos locales                | Implementado; revisión manual exhaustiva pendiente                                                                                                                                  |
| Exportación de copias y manifiesto SHA-256                    | Verificado con fixtures; sin cambios en fuentes ni sobrescrituras                                                                                                                   |
| Fuentes offline, errores de decoder y rutas Unicode           | Pruebas automatizadas satisfactorias                                                                                                                                                |
| Mostrar en Finder                                             | Implementado; validación de la acción manual pendiente                                                                                                                              |
| Empaquetado macOS                                             | Bundle debug local generado, sin Developer ID ni notarización                                                                                                                       |
| Reinicio completo de UI y recuperación de anotaciones         | Reapertura de SQLite probada; ciclo manual de cierre/arranque verificado                                                                                                            |
| FFmpeg/ffprobe distribuidos                                   | Pendiente; decoder provisional Rust autocontenido                                                                                                                                   |
| Forma de onda real, caché regenerable y cancelación           | Implementado; picos, invalidación y límites probados; UI nativa revisada                                                                                                            |
| Loop A/B y decoder separado de la salida                      | Implementado; repetición, seek en pausa y activación tras EOF verificados                                                                                                           |
| Fades, dispositivo de salida y recuperación                   | Implementado: fades lineales de 5 ms en `FadeSource` y selector de dispositivo de salida vía `rodio::cpal` con reporte de error de stream; escucha humana pendiente                 |
| Watcher, exclusiones, retirar fuentes y volumen UUID          | Exclusiones glob configurables y retirada segura de fuentes implementadas (originales intactos); watcher y volumen UUID pendientes                                                  |
| Cola persistente, pausa real, reintentos, timeout del decoder | Cola persistente (`jobs`, migración v3) con pausa cooperativa, cancelación, reintentos acotados y recuperación `running → interrupted` implementados; timeout del decoder pendiente |
| Colecciones, consultas guardadas, rating                      | Implementado en backend (migración v2/v3) y UI (sidebar, toolbar, tabla e inspector); pruebas Rust ok                                                                               |
| Duplicados exactos                                            | Implementado; cambio, desaparición, reaparición y reanálisis verificados con prueba de regresión                                                                                    |
| Backup/restauración consistente                               | Implementado con SQLite backup/restore; acepta respaldos v2 (migra a v3) y v3; probado con catálogos temporales, UI nativa visible                                                  |
| Arrastre nativo a Ableton Live                                | Pendiente de implementación y prueba; Ableton Live 12 Suite está instalado                                                                                                          |
| Benchmarks de 100.000 registros y p95                         | Pendiente; no se declara alcanzado ningún objetivo de rendimiento                                                                                                                   |

## Pruebas ejecutadas

Hardware/plataforma: macOS 26.7.3 (25G342), arm64. Node 26.12.1, npm 11.20.0, Rust/Cargo 1.95.

- `npm run check`: 0 errores, 0 advertencias.
- `npm run build`: SPA estática generada correctamente.
- `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`: revisión sin advertencias.
- Analizador oficial de Svelte: sin problemas en los componentes revisados; sugerencia opcional sobre `bind:this` conservado para Cmd+F.
- `cargo test --manifest-path src-tauri/Cargo.toml`: 19 pruebas satisfactorias: migración v1 → v2 → v3; restauración retrocompatible de respaldo v2 a v3; exclusiones glob y retirada segura de fuentes sin tocar originales; cola persistente (deduplicación, recuperación tras cierre, reintento, cancelación, pausa/reanudación en `JobRunner`); fades lineales estéreo y listado de dispositivos de audio; duplicados exactos y cambios/desapariciones/reapariciones; respaldo y restauración con WAL; catálogo, autorización y paginación; loop WAV, seek y FIFO; picos reales, caché e invalidación, envolvente acotada y audio corrupto.
- `cargo run --manifest-path src-tauri/Cargo.toml --example verify_vertical -- test-fixtures/sonidos --audio`: 7 archivos, incluido uno corrupto, anotaciones recuperadas tras reapertura, SHA-256 idéntico antes/después de exportar. Audio nativo iniciado, seek observado a 60,14 s, pausa/reanudación/detención correctos. Waveform de 7.938.000 frames con seis niveles y reutilización de caché. Loop nativo repetido, rechazo de fileId antiguo, seek pausado y desactivación correctos. Volumen cero: no valida calidad audible ni latencia.
- `cargo run --manifest-path src-tauri/Cargo.toml --example verify_codecs -- test-fixtures/codecs`: verificado en el incremento 02 (no reejecutado en esta entrega); las siete muestras WAV/AIFF/FLAC/MP3/M4A/AAC/OGG pasaron waveform, apertura, seek e inicio de loop.
- `npm run tauri -- build --debug --bundles app`: bundle arm64 actualizado (41,08 MiB).
- Apertura real de la app, lectura del árbol de accesibilidad y captura visual. Diálogo de carpetas operativo. El usuario seleccionó su propia fuente; la UI mostró 2.341 archivos y metadatos (migrados limpiamente a v2 conservando todas las anotaciones existentes).
- UI del incremento 04: vista "Duplicados" en la barra lateral con recuento dinámico, barra resumen con cálculo de espacio redundante en disco, insignias en la lista de sonidos e inspección de todas las ubicaciones físicas del archivo con acción "Mostrar en Finder", preservando la inmutabilidad de los originales.
- Auditoría npm de dependencias de ejecución: sin vulnerabilidades informadas (verificado en incremento anterior).

Las pruebas automáticas usan catálogos temporales y archivos propios. La bandeja del usuario y su catálogo no se usan para las pruebas de anotaciones/exportación. No se ha realizado una escucha humana, prueba dentro de Live, revisión visual interactiva de los paneles del incremento 06, benchmark formal ni validación en un Mac limpio.

Los hashes se invalidan al reescanear un archivo modificado o desaparecido. Reanalizar descarta vínculos cuyo archivo ya no coincide con el catálogo; requiere reescaneo de la fuente para registrar la nueva versión del archivo.

## Próximo incremento

1. Validar manualmente en el paquete QA aislado: restauración, gestión de fuentes/exclusiones, cola persistente (pausa/reanudación/interrupción), selector de salida de audio, colecciones, valoración, consultas y exportación.
2. Implementar y probar manualmente el arrastre nativo hacia Ableton Live 12 Suite y Finder.
3. Añadir watcher de sistema de archivos, identidad `volume_uuid`, timeout del decoder y downmix multicanal; cerrar la decisión sobre FFmpeg/ffprobe.
4. Ejecutar benchmarks con 100.000 registros y mediciones p95 antes de cerrar formalmente la fase 1.
