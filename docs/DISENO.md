# Diseño técnico: fases 1 y 2

Fecha: 2026-12-30. El proyecto se llamaba appcustom hasta la versión 0.2.0.

Cada afirmación lleva su grado de certeza:

- **[doc]**: lo dice la documentación oficial.
- **[código]**: visto en el código de un proyecto real que ya lo hace.
- **[equipo]**: comprobado en un PC real.
- **[por probar]**: criterio técnico, aún sin comprobar. El Hito 1 lo confirma o lo descarta.

## 0. Lo que hay que tener en cuenta de Windows 11 26H2 [equipo]

Comprobado en la build 26300 con dos monitores, uno de ellos en vertical:

- Los monitores pueden tener **coordenadas negativas**: nunca suponer que el origen es 0.
- La barra nativa puede estar ya en ocultación automática. Al restaurar hay que volver a **ese** estado, no al de fábrica.
- Los iconos del escritorio pueden estar ocultos.
- `SHELLDLL_DefView` cuelga directamente de `Progman`. No hay que buscarla en un `WorkerW`, como hacen muchos ejemplos antiguos.
## 1. Barra de tareas

### Decisión: ocultar la barra nativa y mantener Explorer vivo

| | Ocultar y reservar espacio (**elegido**) | Sustituir `explorer.exe` |
|---|---|---|
| Alt+Tab, Win+Tab, notificaciones, apps de la Store | Siguen funcionando: las sirve Explorer | Se pierden o hay que rehacerlas |
| Si nuestro programa falla | Se vuelve a mostrar la barra | Puedes quedarte sin escritorio al iniciar sesión |
| RAM total | Explorer sigue cargado | Menor |
| Permisos | Usuario normal | Cambiar el shell en el registro |

### Cómo se oculta

1. Guardar en disco el estado original (`ABM_GETSTATE`) **antes** de tocar nada.
2. `ABM_SETSTATE` con `ABS_AUTOHIDE`, para que la barra nativa libere su espacio.
3. Ocultar `Shell_TrayWnd` y **todas** las `Shell_SecondaryTrayWnd`.
4. Escuchar `EVENT_OBJECT_SHOW` con `SetWinEventHook` y volver a ocultarlas cuando Explorer las muestre, sin sondeos. ManagedShell hace exactamente esto [código].
5. Al recibir `TaskbarCreated` (Explorer se ha reiniciado), repetir el proceso y registrar de nuevo nuestras barras.

**Riesgo [por probar]:** como la nativa se oculta *después* de mostrarse, puede verse un parpadeo en el borde inferior. Seelen UI lo evita inyectando una DLL en `explorer.exe` [código]. No lo haremos de entrada: la inyección puede chocar con antivirus y sistemas antitrampas y complica la seguridad. Solo se estudiará si el parpadeo es real.

### Nuestra barra en cada monitor

- **Siempre visible:** `ABM_NEW` → `ABM_QUERYPOS` → `ABM_SETPOS`, usando el rectángulo que devuelve el sistema [doc]. Las ventanas maximizadas lo respetan.
- **Oculta automáticamente:** no reserva espacio. No usaremos `ABM_SETAUTOHIDEBAR`: solo admite una barra oculta por borde [doc] y la nativa puede tener el sitio cogido. Será una ventana superpuesta, más una franja casi invisible de 1–2 px que detecta el ratón. Así no hace falta vigilarlo todo el tiempo.
- **Pantalla completa:** `ABN_FULLSCREENAPP` manda la barra al fondo [doc]. En juegos se desactiva también la franja del borde.
- **Identidad del monitor:** por su ruta de dispositivo (EDID), nunca por `\\.\DISPLAY1`, que puede cambiar de número.

## 2. Tecla Windows

### Decisión: dejarla pasar y neutralizar solo la pulsación suelta

Bloquear la tecla rompería todos los atajos. En su lugar, con `WH_KEYBOARD_LL`:

```text
Win abajo           → dejar pasar; suelta = sí; pedir a otro hilo que pulse vkE8
cualquier otra tecla
o clic              → dejar pasar; suelta = no
Win arriba, suelta  → dejar pasar y abrir o cerrar nuestro lanzador
Win arriba, resto   → dejar pasar
```

Windows cree que hay un atajo en curso y no abre Inicio. `vkE8` no está asignada a nada. No se retiene ni se retrasa ninguna pulsación de Win.

**Comprobado el 2026-12-30:** 50 aperturas y 50 cierres seguidos sin que apareciera Inicio. Las pruebas obligaron a cambiar el plan inicial:

- **Inyectar dentro del gancho** hacía que dejara de recibir teclas. Ahora inyecta un hilo aparte.
- **Registrar el teclado con Raw Input** (la idea inicial para vigilar el gancho) hace que Windows ignore `vkE8` cuando nuestra ventana tiene el foco. Se eliminó; el gancho se reinstala cada minuto.
- **Inicio, Buscar y la Vista de tareas** cubren toda la pantalla: hay que excluirlos al detectar juegos.

Además, las teclas inyectadas llevan una marca en `dwExtraInfo`, el estado se corrige solo si Win+L se traga la liberación, y Ctrl+Esc también abre el lanzador. A pantalla completa el gancho se retira.
### Límites

- **Programas abiertos como administrador:** con uno en primer plano, el gancho puede no recibir las teclas; PowerToys documenta esa limitación. Ahí se abriría el Inicio normal. Solución futura: `uiAccess`, que exige firmar el programa e instalarlo en una carpeta protegida. No ejecutaremos todo como administrador.
- **Win+T, Win+B y Win+1…9** actúan sobre la barra nativa, que estará oculta. Son la excepción a "no tocar los atajos": los atenderá nuestra barra.

## 3. Clic derecho

### a) Escritorio: menú propio

`WH_MOUSE_LL` en su propio hilo, que sale de inmediato salvo con el botón derecho, y que se retira durante juegos a pantalla completa para no añadir latencia.

1. Al pulsar, comprobar si la ventana bajo el cursor pertenece a `Progman`.
2. Si no, dejar pasar.
3. Si sí, retener el clic y averiguar en otro hilo (MSAA) si hay un icono debajo.
4. **Fondo vacío:** se abre nuestro menú. **Icono:** se devuelve el clic y sale el menú de Windows, que tiene las opciones de ese archivo.

Se retienen la pulsación y la liberación juntas: tragar solo una dejaría el escritorio a medio seleccionar. Mayús+clic derecho deja pasar siempre el menú nativo.

Se descarta *subclassing* porque obliga a inyectar código en Explorer.

**Comprobado el 2026-12-30:** en el fondo sale nuestro menú; sobre un icono, el de Windows, con clics de 0, 60 y 400 ms. Con unos 1800 movimientos de ratón por segundo, el gancho gasta un 2,6 % de un núcleo; con el ratón quieto, nada.

### b) Explorador de archivos: no se sustituye

No hay forma admitida de dibujar un menú propio ahí. Opciones reales:

- **Volver al menú clásico.** Desde KB5132061 (noviembre de 2026) la clave de siempre no basta. Una guía externa, probada en la 26300.9974, indica que hacen falta dos:
  `HKCU\Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32` y
  `HKCU\Software\Classes\CLSID\{51668040-5e31-4023-bbe3-149163bd80f1}\InprocServer32`, ambas con valor vacío.
  Será un ajuste **opcional, desactivado y reversible**, porque Microsoft puede volver a romperlo.
- **Añadir entradas propias** con `IExplorerCommand`: exige identidad de paquete [doc], es decir, un paquete firmado. Se deja para más adelante.

## 4. Datos del sistema

| Función | API | Estado |
|---|---|---|
| Ventanas abiertas | `EnumWindows` + `DWMWA_CLOAKED` + estilos; cambios con `SetWinEventHook` | Sólido |
| Iconos | `WM_GETICON` con tiempo límite → `SHGetFileInfoW`; apps de la Store por su AppUserModelID | Sólido |
| Miniaturas en vivo | `DwmRegisterThumbnail` | Sólido |
| Volumen | `IAudioEndpointVolume` con avisos | Sólido |
| Cambiar salida de audio | `IPolicyConfig` | **No documentado** |
| Reproducción actual | `GlobalSystemMediaTransportControlsSessionManager` | Sólido |
| Red, Wi-Fi, Bluetooth, batería | APIs WinRT y Win32 | Sólido |
| Brillo | DDC/CI en monitores de sobremesa | Depende de cada monitor |
| Temperatura GPU | NVML (NVIDIA); otras marcas aparte | Parcial |
| Escritorios virtuales | La API pública no los enumera | **No documentado**: se aísla y se apaga si falla |
| Iconos de bandeja | Ventana espía `Shell_TrayWnd` que recibe `WM_COPYDATA` y lo reenvía a Explorer | **No documentado**; hecho y probado el 2026-12-30, también tras reiniciar Explorer |
| Globos con números de otras apps | Se envían a la barra nativa | Sin vía limpia: no se promete |
| No molestar | Sin API pública para cambiarlo | Se abre el panel de Windows |

Regla: lo no documentado va en módulos separados que, si fallan, se ocultan. Nunca se muestran datos inventados.

## 5. Tecnología de interfaz

### Proceso residente: `windows` (windows-rs) + Windows.UI.Composition + Direct2D/DirectWrite

| Opción | Reposo | Efecto cristal | Animación | Veredicto |
|---|---|---|---|---|
| **Composition + Direct2D** | Sin bucle de dibujo | Nativo | La ejecuta el compositor de Windows | **Elegido** |
| Slint | Bajo con render por CPU | Solo el material de la ventana | En nuestro proceso | Bien para el configurador |
| egui | Redibuja todo en cada cambio | Solo el material de la ventana | En nuestro proceso | Descartado |
| iced / wgpu | Cifras publicadas de 100 MB o más | Solo el material de la ventana | En nuestro proceso | Demasiada RAM |
| windows-reactor (WinUI 3) | Requiere Windows App Runtime | Nativo | Nativa | En fase previa y pesado |

Las cifras de RAM publicadas son casos sueltos, no comparativas rigurosas.

Por qué:

- **Fluidez:** las animaciones de muelle las calcula el compositor, fuera de nuestro proceso. No se atascan si estamos ocupados.
- **Reposo:** sin animación no se ejecuta código nuestro; solo temporizadores como el del reloj.
- **Cristal:** `DWMWA_USE_HOSTBACKDROPBRUSH` (desde la build 22000 [doc]) permite el desenfoque de fondo. El material automático (`DWMWA_SYSTEMBACKDROP_TYPE`) puede volverse opaco al perder el foco, y una barra casi nunca lo tiene [por probar].
- **Negro OLED:** los temas de negro puro pintan `#000000` sin desenfoque.

Los nuevos `windows-composition` y `windows-canvas` de Microsoft (0.101) son más cómodos, pero al primero no le he encontrado métodos de muelle ni de desenfoque de fondo. Usaremos el crate `windows` directamente, envuelto en `crates/ui`.

**Sobre los 15–30 MB:** es el objetivo, no una garantía. Solo cargar el controlador gráfico ocupa parte. Se medirá la memoria privada en el Hito 1; si se pasa, se probará a dibujar las piezas por CPU, ya que son pequeñas.

### Configurador: Slint

Se cierra al terminar, así que su RAM importa menos que su acabado. Es declarativo, trae animaciones y se puede usar gratis en proyectos abiertos bajo GPLv3 o su licencia sin coste. La vista previa fiel es **la propia barra real**, que se queda visible mientras el configurador está abierto. El dibujo de dentro de la ventana es una maqueta: imita tamaños y colores, pero no el desenfoque.

## 6. Arquitectura

```text
studio.exe ──(aviso)───────► daemon.exe ◄──(vigila)── daemon.exe --guard
     │                          ▲                          │
     └──► config.toml ──────────┘                          └──► restaura Windows
```

- `crates/core`: configuración, temas, IPC y restauración.
- `crates/win_hooks`: teclado, ratón, barra nativa, AppBar y monitores.
- `crates/ui`: **añadido a tu propuesta**. Dibujo y animación de la barra, el lanzador y los paneles.
- `crates/daemon`: barra, lanzador, menú y paneles.
- `crates/studio`: configurador.

El configurador guarda `config.toml` y avisa con un evento con nombre de Windows, válido solo en la sesión del usuario. Hace lo mismo que el *named pipe* previsto con mucho menos código. `config.toml` se escribe en un temporal y se renombra, para que nunca quede a medias; si es inválido, se conserva la última versión buena.

### Restauración de emergencia

Un segundo proceso mínimo, `--guard`, resuelve lo que el principal no puede:

- **Si el principal se cierra o falla**, restaura la barra al instante.
- **El atajo Ctrl+Mayús+Alt+R lo registra el vigilante**, así que funciona aunque el principal esté colgado.
- `daemon.exe --restore` hace lo mismo sin nada en marcha, a partir del estado guardado.
- Si se cierran ambos a la vez, el siguiente arranque ve el estado pendiente y restaura primero.
- Tras 3 fallos seguidos, deja de arrancar solo.

Último recurso: Ctrl+Mayús+Esc y reiniciar "Explorador de Windows".

## 7. Hito 1

Incluye: ocultar y restaurar la barra nativa, una barra por monitor (con reloj y ventanas abiertas reales), tecla Win con lanzador básico, vigilante y atajo de emergencia.

Se da por bueno cuando:

1. Tras forzar el cierre del proceso principal, la barra vuelve en menos de 1 s, con su ocultación automática original.
2. Win suelta abre el lanzador 50 veces seguidas sin que asome Inicio.
3. Funcionan Win+E, D, R, L, Tab, V, flechas y Win+Mayús+S.
4. Una ventana maximizada respeta la barra fija y ocupa entero el monitor donde se oculta sola.
5. Reiniciar Explorer no deja dos barras.
6. CPU en reposo cercana al 0 % y RAM privada medida y anotada.

Hace falta instalar Rust (`rustup`) y Visual Studio Build Tools con C++ y el SDK de Windows.

## 8. Licencias

Seelen UI es AGPL y Zebar GPL: se estudian, no se copia su código. ManagedShell es Apache-2.0. Este proyecto es MIT, y el configurador usa Slint con su licencia gratuita.

## Fuentes

- Microsoft: [LowLevelKeyboardProc](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc), [barras de aplicación](https://learn.microsoft.com/en-us/windows/win32/shell/application-desktop-toolbars), [ABM_SETSTATE](https://learn.microsoft.com/en-us/Windows/win32/shell/abm-setstate), [atributos DWM](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute), [menú del Explorador](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/integrate-packaged-app-with-file-explorer)
- Código: [ManagedShell](https://github.com/cairoshell/ManagedShell), [Seelen UI](https://github.com/eythaann/Seelen-UI), [windows-rs](https://github.com/microsoft/windows-rs), [systray-util](https://lib.rs/crates/systray-util), [win-hotkeys](https://docs.rs/win-hotkeys/0.5.1/src/win_hotkeys/hook.rs.html)
- Otros: [A_MenuMaskKey de AutoHotkey](https://www.autohotkey.com/docs/v2/lib/A_MenuMaskKey.htm), [PowerToys como administrador](https://learn.microsoft.com/en-us/windows/powertoys/administrator), [menú clásico tras KB5132061](https://pureinfotech.com/bring-back-classic-context-menu-windows-11/), [licencia de Slint](https://github.com/slint-ui/slint/blob/master/LICENSE.md), [RAM con wgpu](https://redlib.hbubli.cc/r/rust/comments/17np5sl/rust_guis_why_are_modern_graphics_apis_so_heavy)

## 9. Actualizaciones

El configurador consulta la última *release* de GitHub **solo cuando se pulsa el botón**. Descarga los dos programas por HTTPS y no instala nada si su SHA-256 no coincide con el que publica GitHub. El cambio es de todo o nada y, si la barra nueva no arranca, se recupera la anterior.

Esto confía en la cuenta de GitHub que publica: quien la controle puede publicar una actualización. Por eso esa cuenta debe tener verificación en dos pasos. Una firma con clave aparte lo reforzaría y queda pendiente.

**Cambio de nombre:** la 0.1.0 busca `appcustom-daemon.exe` y `appcustom-studio.exe`. Cada versión los publica también con esos nombres; al abrirse así, el configurador crea `onyx.exe` y `onyx-studio.exe`, pasa a usarlos y borra los antiguos. Los eventos internos conservan el nombre viejo por el mismo motivo. No hay que crear otro repositorio llamado `appcustom`, porque rompería la redirección de GitHub.

## 10. Juegos con antitrampas

Por defecto Onyx sigue puesto sin ganchos de teclado ni ratón y sin inyectar teclas; opcionalmente se apaga entero. Los reconoce por tres vías: procesos de antitrampas que solo existen durante el juego, una lista de juegos conocidos con su ventana abierta, y archivos de antitrampas en la carpeta del programa o en las superiores. No cuentan los antitrampas que arrancan con Windows, como Vanguard, porque lo dejarían apagado siempre.

Queda `onyx.exe --after-game`: sin ganchos, ventanas ni atajos, mira cada 2 s si el juego sigue abierto y vuelve tras tres respuestas negativas seguidas. Probado el 2026-12-30 con un programa simulado, no con un antitrampas real.

**Tecla Windows sin gancho:** `RegisterHotKey(MOD_WIN, VK_LWIN)` funciona, pero llega al pulsar, antes de saber si es Win+E, y no evita que se abra Inicio. En ese instante Windows sí deja cambiar `SPI_SETFOREGROUNDLOCKTIMEOUT`: se pone a 0 durante 1,2 s y después se restaura. Cuando `EVENT_SYSTEM_FOREGROUND` anuncia el Inicio, se le envía `WM_CLOSE` y se muestra el lanzador.

Al cerrarlo hay que **devolver el foco al juego a propósito**. Si no, puede quedar sin foco ninguna ventana, y el juego se calla e ignora los clics; pasó con Fortnite en la 0.4.1. No se usa `AttachThreadInput` con juegos: ata su entrada a la nuestra.

Probado el 2026-12-30 con un juego simulado a pantalla completa sin bordes: 10 de 10 al abrir y al volver, y sin quedarse colgado pulsando la tecla hasta 13 veces seguidas.

**Que no se vea el Inicio:** cerrarlo al aparecer deja escapar algún fotograma al machacar la tecla. Se hace transparente de antemano con `WS_EX_LAYERED` y alfa 0, igual que la barra nativa; `DWMWA_CLOAK` da acceso denegado y una región vacía no tiene efecto. El vigilante lo deshace si Onyx falla. Medido: 0 de 2.059 fotogramas.
