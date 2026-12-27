# Audio Atlas

Biblioteca de audio local para macOS. Incremento 07 ejecutable de la [propuesta](.agents/docs/Audio-Atlas-propuesta-y-prompt-tecnico.md), pendiente de validación manual interactiva (arrastre en Ableton Live, escucha humana y QA visual).

Para retomar el desarrollo, empieza por el [contexto y avance en `.agents/docs`](.agents/docs/README.md).

## Desarrollo

Probado en macOS 26.7.3, Apple Silicon arm64, Node 26.12.1, npm 11.20.0 y Rust 1.95. Requiere Command Line Tools de Xcode. La versión mínima configurada es macOS 13; aún no se ha probado en esa versión, Intel ni Windows.

```sh
npm ci
npm run desktop
```

`npm run dev` abre únicamente la interfaz web en `http://127.0.0.1:1420`: las acciones nativas están desactivadas. No hay una biblioteca ficticia ni un backend web. El servidor de Vite es exclusivo del desarrollo.

```sh
npm run check
npm run build
npm run test:native
npm run fixtures
npm run tauri -- build --debug --bundles app
```

La aplicación de desarrollo queda en `src-tauri/target/debug/bundle/macos/Audio Atlas.app`. El bundle contiene la interfaz, SQLite y el decoder Rust. No necesita Node, Python ni FFmpeg instalado para las funciones actuales. No está firmado con identidad Developer ID ni notarizado; no es un paquete de distribución.

## Primer uso

1. Abre la aplicación de escritorio y pulsa **Añadir carpeta**. Puedes elegir `test-fixtures/sonidos` después de ejecutar `npm run fixtures`.
2. Selecciona un archivo, pulsa **Escuchar** y mueve el control de posición. Doble clic también reproduce. El reproductor permite pausa, volumen y navegación anterior/siguiente.
3. En **Preescucha**, pulsa **Generar forma de onda** para analizar el audio real. Puedes buscar una posición sobre la onda y detener el análisis. Define A y B en segundos (o usa **Marcar A/B**) y pulsa **Activar loop**; el intervalo sólo afecta a la preescucha y dura al menos 0,05 s.
4. Escribe etiquetas separadas por comas y notas; pulsa **Guardar cambios**. El corazón guarda el favorito y las anotaciones del inspector.
5. Busca por nombre, ruta relativa, etiquetas o notas. Combina fuente, favoritos y formato. Los resultados se consultan en páginas de 100 mediante cursor.
6. Añade archivos con **+** a la bandeja de sesión (persistente en SQLite entre reinicios). **Exportar copias** comprueba el espacio libre antes de empezar, muestra progreso con opción de cancelar y crea una carpeta de sesión duradera con SHA-256 y `manifest.json`, sin sobrescribir archivos existentes. También puedes **arrastrar sonidos directamente hacia Ableton Live o Finder** desde cualquier fila lista, desde el botón **Arrastrar** del inspector o en lote con **Arrastrar lote** en la barra de sesión (siempre en modo copia/referencia, sin mover originales).
7. Cierra y abre la app: fuentes (con identidad `volume_uuid` en macOS), archivos, favoritos, etiquetas, notas, colecciones y bandeja de sesión permanecen en SQLite. Una fuente desconectada —o un volumen distinto montado en la misma ruta— conserva sus entradas sin marcarlas como perdidas. El botón de reescaneo aparece al seleccionar una fuente.

Puedes organizar archivos en **Colecciones**, guardar búsquedas y asignarles una valoración. La vista **Duplicados** agrupa copias con el mismo SHA-256 y permite localizar cada archivo en Finder; no elimina originales. El reescaneo invalida hashes de archivos modificados o desaparecidos. **Reanalizar** también descarta asociaciones obsoletas; si cambió el audio, reescanea la fuente para catalogar su nueva versión antes de calcular el nuevo hash.

Al seleccionar una fuente, el botón **Gestionar fuente y exclusiones** permite configurar patrones glob (`Backups`, `Ableton Project Info`, `*.tmp`, `temp/*`) y quitar la fuente del catálogo sin borrar los archivos de audio en disco. La vista **Cola** muestra los trabajos de escaneo persistidos en SQLite, con pausa, reanudación, cancelación, reintentos y recuperación automática como `interrupted` si la app se cierra a mitad de un escaneo.

En la parte inferior de la barra lateral, **Respaldar catálogo** crea una copia consistente de SQLite en la carpeta elegida, incluso con WAL activo. **Restaurar catálogo…** prepara un respaldo válido (v2, v3 o v4) para aplicarlo al cerrar y volver a abrir la aplicación; antes del cambio se guarda una copia de recuperación del catálogo anterior en el directorio de datos. El respaldo contiene organización y rutas, pero no los archivos de audio.

En el reproductor inferior puedes seleccionar el dispositivo de salida de audio del sistema. El motor aplica fades lineales cortos de 5 ms al iniciar, reanudar, hacer seek, pausar o detener para reducir clics, y realiza downmix estéreo en preescucha para archivos multicanal (3 a 16 canales) sin modificar el original.

Atajos: **Cmd+F** busca; **Espacio** reproduce/pausa cuando el foco no está en un control; flechas arriba/abajo seleccionan cuando el foco está fuera de los controles. No se capturan letras ni espacio durante la edición.

## Datos y límites

El catálogo está en `~/Library/Application Support/studio.audioatlas.desktop/catalog.sqlite`. La app no modifica audios ni escribe etiquetas dentro de ellos. SQLite usa WAL: no copies sólo el archivo principal con la app abierta. El respaldo y la restauración coordinada están implementados; la restauración requiere reiniciar la aplicación y no sustituye a una copia de los audios.

Se prueban WAV reales generados localmente y un corpus propio convertido a WAV, AIFF, FLAC, MP3, M4A, AAC y OGG. Las siete muestras superaron generación de onda, apertura, seek e inicio de loop; esto no cubre todas las variantes ni garantiza precisión de loop en formatos comprimidos. Symphonia detecta el contenido y obtiene el códec; WAV, AIFF, FLAC, MP3, AAC, M4A y OGG son candidatos por extensión y dependen de los códecs admitidos. La columna **Formato** refleja la extensión; el inspector muestra además el códec detectado. La validación completa de cada combinación de contenedor y códec está pendiente. No se analiza BPM ni tonalidad.

El motor provisional Rodio/Symphonia decodifica en un hilo dedicado y alimenta la salida mediante un búfer fijo, sin enviar PCM al frontend. Admite de 1 a 16 canales (aplicando downmix determinista a estéreo en preescucha a partir de 3 canales, sin tocar el archivo original). Permite elegir dispositivo de salida vía `rodio::cpal` y aplica fades lineales de 5 ms al iniciar, pausar, reanudar, hacer seek o detener. La forma de onda se calcula por bloques bajo demanda y se guarda en una caché regenerable por SHA-256, limitada a 128 entradas. El loop A/B mantiene memoria acotada. La validación audible de los fades/downmix, la recuperación en vivo ante desconexión de hardware y la prueba manual soltando un arrastre dentro de Ableton Live siguen pendientes. La cancelación del escaneo se comprueba entre archivos, no interrumpe una llamada al decoder.

Consulta [estado y validación](docs/STATUS.md), [arquitectura](docs/ARCHITECTURE.md) y [dependencias y licencias](docs/DEPENDENCIES.md).
