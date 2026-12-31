<p align="center"><img src="assets/banner.jpg" alt="Onyx" width="760"></p>

[English](README.md)

# Onyx

Barra de tareas y lanzador para Windows 11, escritos en Rust. Sustituyen a los de Windows sin inyectar código en otros programas y sin privilegios de administrador.

> **Estado: en desarrollo.** Dentro de las carpetas se usa el menú contextual de Windows.

## Qué hace

- **Oculta la barra de Windows** y pone una propia en cada monitor: un dock flotante en el principal y una barra de lado a lado en los demás. Las ventanas maximizadas acaban justo encima; si prefieres, se puede ocultar sola.
- **La tecla Windows sola abre el lanzador.** Los atajos con Win no se bloquean. Con un juego o un vídeo a pantalla completa sale también la barra.
- **Dock que se transforma:** si está siempre visible, se estira hasta ser una barra recta mientras haya una ventana maximizada.
- **Arrastra las apps** para ordenarlas. Las ancladas van siempre delante.
- **Clic derecho en una app de la barra:** nueva ventana, anclar, cerrar o finalizar tarea. El clic central abre otra ventana.
- **Español e inglés**, se elige en el configurador.
- **Bloquear, suspender, reiniciar o apagar** desde el lanzador o con clic derecho en una zona vacía de la barra.
- **Junto al reloj:** iconos de otros programas, red y volumen. La rueda sobre el altavoz cambia el volumen; el clic abre un panel. Bajando la rueda dentro del panel aparece el volumen de cada app. El icono de red muestra tu conexión y las redes wifi cercanas. Se pueden añadir Bluetooth, ajustes, recortes y más.
- **Vista previa** de las ventanas al dejar el ratón sobre una app, con los botones de la música si está sonando.
- **Tres estilos de barra:** dock flotante, cápsula de cristal o borde a borde.
- **Lanzador a tu gusto:** apps más usadas, lista de la A a la Z o solo el buscador, con tarjetas opcionales de hora, tiempo, calendario, música y estado del PC.
- **Panel de control** (opcional) con red, Bluetooth, volumen, brillo, música y temas en una sola tarjeta.
- **Spotify en la barra** (opcional): carátula, título, progreso y botones, sin iniciar sesión. También vale para otros reproductores.
- **A tu gusto:** colores, temas, tipografía, espacio entre apps, icono de inicio (o tu propia imagen) y formato del reloj.
- **Clic derecho en el escritorio:** menú propio en el fondo. Sobre un icono sale el de Windows; con Mayús, también en el fondo.
- **En los juegos se aparta:** a pantalla completa retira los ganchos de teclado y ratón y las barras, y la tecla Windows abre el Inicio normal. Con navegadores y reproductores de vídeo conocidos, la tecla sigue abriendo Onyx.
- **Si falla, devuelve Windows a su estado.** Un segundo proceso vigila al principal.

## Volver a Windows

El interruptor de abajo a la izquierda en el configurador lo desactiva y activa todo. Estas opciones también restauran la barra original:

1. `Ctrl+Mayús+Alt+R`
2. Escribir "Restaurar Windows" en el lanzador
3. `onyx.exe --restore`

Si nada responde, abre el Administrador de tareas (`Ctrl+Mayús+Esc`) y reinicia "Explorador de Windows".

## Instalar

Descarga `onyx.exe` de [Releases](https://github.com/nickydesuu/onyx/releases/latest), ponlo en una carpeta tuya y ábrelo. La primera vez descarga el configurador (`onyx-studio.exe`) en la misma carpeta; déjalos juntos. Los programas no están firmados, así que Windows puede mostrar un aviso la primera vez. Desde entonces Onyx se abre con Windows; puedes apagarlo en la página Comportamiento del configurador.

Para actualizar, abre el configurador y ve a **Actualizaciones**.

**Juegos con antitrampas:** Onyx los detecta solo. Mientras están abiertos sigue a la vista, pero deja de escuchar el teclado y el ratón y no simula ninguna tecla. La tecla Windows sigue abriendo el lanzador: Windows avisa y Onyx ocupa el sitio de su Inicio. Si prefieres lo más seguro, en la página Juegos puedes hacer que se apague entero hasta que cierres el juego. Ninguna detección es perfecta: si alguno se escapa, añádelo en la página Juegos del configurador.

## Compilar

Hacen falta [Rust](https://rustup.rs) y Visual Studio Build Tools con C++ y el SDK de Windows.

```powershell
cargo test --workspace
cargo build --release
.\target\release\onyx.exe
```

## Ajustes

Abre `onyx-studio.exe`, o escribe "onyx" en el lanzador. Los cambios se guardan y se ven al momento en la barra real. Ahí también está la opción de abrir la barra al iniciar Windows, encendida de fábrica. Al cerrarlo no queda nada en marcha.

También se puede editar a mano `%USERPROFILE%\.onyx\config.toml`. Después, escribe "Recargar ajustes de la barra" en el lanzador. El configurador respeta tus comentarios en ese archivo. Para dar a un monitor su propia regla:

```toml
[[monitor]]
id = "GSM5BB4"      # parte del identificador; aparece en daemon.log
style = "edge"      # "dock" o "edge"
auto_hide = false
height = 44.0
icon_size = 26.0
all_windows = false # solo las ventanas de ese monitor
```

`theme.glass = false` pinta negro puro para OLED.

**Velocidad de las animaciones:** escribe "animaciones" en el lanzador y elige lentas, normales, rápidas o ninguna. En el archivo es `speed` dentro de `[motion]`: `slow`, `normal`, `fast` u `off`.

**Comandos propios en el menú del escritorio:** añade uno o varios bloques al archivo. `run` admite programas, archivos, carpetas y direcciones web; `args` es opcional.

```toml
[[menu.command]]
name = "Mis proyectos"
run = 'C:\Users\yo\Proyectos'
```

**Iconos siempre visibles:** elige en la página Iconos del configurador qué apps en segundo plano están siempre en la barra. Las que no toques siguen lo que diga Configuración de Windows > Personalización > Barra de tareas. El resto queda tras la flecha.

## Límites conocidos

- Los iconos de programas abiertos como administrador pueden no responder a los clics.
- El reloj no abre el calendario.
- Con un programa abierto como administrador en primer plano, la tecla Windows puede abrir el Inicio normal.
- `Win+T`, `Win+B` y `Win+1…9` siguen apuntando a la barra nativa oculta.
- El buscador no admite teclados con composición (japonés, chino…).
- Si el controlador gráfico se reinicia, hay que reiniciar el programa.

## Estructura

| Carpeta | Contenido |
|---|---|
| `crates/core` | Ajustes, estado de restauración, búsqueda y lógica de la tecla Windows |
| `crates/win_hooks` | Barra nativa, teclado, monitores y ventanas |
| `crates/ui` | Dibujo y animaciones |
| `crates/daemon` | Barra, lanzador y vigilante |
| `crates/studio` | Configurador visual, hecho con [Slint](https://slint.dev) |

El diseño y sus porqués están en [docs/DISENO.md](docs/DISENO.md).

## Publicar una versión

Cambia `version` en `Cargo.toml` (por ejemplo, de `0.2.0` a `0.3.0`), cuenta lo nuevo en `CHANGELOG.md`, ejecuta `cargo check` para que `Cargo.lock` se entere y haz push a `main`. GitHub la prueba, la compila y la publica sola en unos minutos. Con el mismo número no publica nada, solo pasa las pruebas.

## Licencia

[MIT](LICENSE). El configurador usa [Slint](https://slint.dev) con su licencia gratuita, que pide mostrar su logotipo.
