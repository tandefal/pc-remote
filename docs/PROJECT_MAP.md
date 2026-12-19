# Карта проекта PC Remote

## Общая архитектура

Каждая Windows-установка управляет одним компьютером; Android-клиент может хранить несколько сопряжённых Windows-компьютеров и переключаться между ними. Единый WPF-процесс содержит интерфейс, трей, ASP.NET Core Minimal API, HTTPS, DNS-SD и Win32-операции. Android-клиент на Kotlin/Compose обнаруживает ПК через NSD, проверяет TLS-отпечаток из одноразового QR-кода и использует отдельный токен для каждого компьютера.

```text
Android UI → ViewModel → NSD / HTTPS API → WPF-процесс → проверка авторизации → Win32
                               ↑                  ↓
                    Android Keystore        DPAPI-хранилище
```

## Структура проекта

```text
AGENTS.md                                  постоянные правила Codex
README.md                                  сборка, установка и использование
docs/PROJECT_MAP.md                        эта карта
packaging/Build-Release.ps1                сборка All/Windows/Android, постоянная Android-подпись, SHA-256
packaging/windows/PCRemote.iss             установщик Windows с выбором папки
windows/PCRemote.Windows/
  PCRemote.Windows.csproj                  WPF WinExe + ASP.NET Core
  App.xaml(.cs)                            запуск, mutex, IPC, жизненный цикл
  MainWindow.xaml(.cs), MainWindow.Monitoring.cs  главная, устройства, настройки, цикл локального чтения
  DashboardTelemetry.cs, MetricSparkline.cs    форматирование снимка и графики загрузки за минуту
  DesktopWidget.xaml(.cs)                       перемещаемое компактное окно с метриками
  Styles/Controls.xaml                     общая тёмная палитра и шаблоны WPF
  Models/Contracts.cs                      настройки и API-модели
  Services/                                сеть, безопасность и Win32
android/
  settings.gradle.kts, build.gradle.kts    конфигурация сборки
  gradlew(.bat), gradle/wrapper/            Gradle Wrapper 8.13
  app/build.gradle.kts                     Android-модуль и зависимости
  app/src/main/AndroidManifest.xml          разрешения и точка входа
  app/src/main/java/dev/pcremote/app/       Compose UI и состояние
  app/src/main/java/dev/pcremote/app/data/  сеть, NSD и Keystore
  app/src/androidTest/                      тест реального HTTPS-клиента на эмуляторе
tests/PCRemote.Checks/                     безопасные Windows/HTTPS integration checks
.github/workflows/checks.yml              CI: Windows build, storage/network policy checks, Android build/lint
tests/Test-Android.ps1                     сборка и запуск сквозной проверки на эмуляторе
```

Windows сохраняет зашифрованный DPAPI JSON в `%LocalAppData%/PCRemote/settings.dat`. Android хранит зашифрованный AES-GCM ключом Android Keystore список привязок и выбранный компьютер; одиночная привязка прежней версии переносится автоматически.

## Windows

- `App.xaml.cs` — единственный экземпляр через mutex; named pipe активирует существующее окно; управляет сервером и треем.
- `MainWindow.xaml(.cs)` — русский адаптивный интерфейс с glyph-иконками Segoe MDL2 Assets, единая тёмная тема, выделение текущего экрана, QR и управление устройствами; выбор сетевого интерфейса при добавлении телефона, смена выбора перевыпускает одноразовый QR.
- `MainWindow.Monitoring.cs` обновляет общую модель `DashboardTelemetry` каждые две секунды только при видимой главной или открытом виджете. `DesktopWidget` не зависит от окна в трее; положение, видимость при запуске и закрепление сохраняются в AppSettings. История живёт только в памяти.
- `Services/TrayService.cs` — значок, двойной клик, «Открыть» и «Выход».
- `Services/AutoStartService.cs` — HKCU Run без повышения прав; по умолчанию выключен, включается пользователем.
- `Styles/Controls.xaml` — палитра, карточки, кнопки, навигация, поле ввода и переключатель.
- `Services/ThemeService.cs` — цветовые акценты, оформление боковой панели и тёмный нативный заголовок с системными кнопками. Выбор сохраняется в AppSettings.AccentId.
- `Services/UpdateService.cs` — ручная проверка последнего стабильного GitHub Release с Windows-установщиком по версии в имени файла, скачивание установщика с проверкой размера/SHA-256; окно запускает установщик и корректно завершает приложение.
- `Services/ServerHost.cs` — Kestrel HTTPS, Minimal API, локальная адресная проверка и проверка интерфейса назначения Ethernet/Wi-Fi, лимит тела 16 КиБ и 120 запросов в минуту на адрес, bearer-фильтр, отложенное сохранение LastSeen раз в 60 секунд и при выходе, DNS-SD только с частными IPv4 активных адаптеров. Ручной список включает виртуальные адаптеры без шлюза; явно выбранные сети вне частных диапазонов разрешаются только на интерфейсе назначения и для его IPv4-подсети не шире /8.
- `Services/CertificateService.cs` — локальный RSA-сертификат и SHA-256 fingerprint.
- `Services/PairingService.cs` — трёхминутный одноразовый секрет, лимит попыток, уникальный device token; QR содержит IPv4 выбранного активного интерфейса, включая виртуальный; недоступный интерфейс отклоняется. Выбранные сети сохраняются в AppSettings.PairedInterfaceIds после успешного сопряжения. До него выбранная сеть разрешена только на время действующего QR.
- `Services/SecureStore.cs` — атомарная запись и DPAPI CurrentUser; ошибки чтения сохраняют исходный файл и запрещают запись этим экземпляром.
- `Services/WindowsAppService.cs` — видимые окна и приложения с действующим значком трея (Shell_NotifyIconGetRect; идентификаторы из NotifyIconSettings и стандартный диапазон 0–16), включая message-only окна; скрытые окна сами по себе не добавляются. Группировка по точному executable path, иконки; асинхронный запрос на выход (для установленного Steam — -shutdown) и завершение только индивидуально проверенных процессов; Steam web helpers включаются по точному пути и проверенной живой родительской цепочке, игры исключены; наблюдение повторного запуска ограничено одной секундой; проверка PID/start time/path, владельца, сеанса и критичности; случайные идентификаторы снимков действуют 2 минуты.
- `Services/CommandService.cs` — последовательное выполнение, десятиминутная дедупликация request id, LockWorkStation и ExitWindowsEx для перезагрузки/выключения.

- `Services/SystemMonitor.cs` — общий кэш снимков CPU/GPU через LibreHardwareMonitorLib, RAM и uptime через Win32; сбор при SSE-подписчиках или видимом локальном интерфейсе, изоляция ошибок отдельных устройств, отсутствующие датчики — null.
- `Services/SessionState.cs` — чтение состояния блокировки текущего сеанса через WTS; неизвестное состояние передаётся как null.
- `GET /api/v1/events` — авторизованный SSE: начальное состояние, список приложений и monitoring (sampledAt, cpu, gpus со стабильными id, memory в байтах, uptimeSeconds), сверка каждые 2 секунды только при открытом потоке; неизменившиеся данные заменяются heartbeat. Токен проверяется повторно, отзыв закрывает поток. Идентификаторы неизменившихся снимков приложений сохраняются.

## Android

- `MonitoringPanel.kt`, `data/Monitoring.kt` — компактные карточки CPU, каждой GPU, памяти и времени работы во вкладке «Система»; загрузка и температура рядом с графиками за 60 секунд по монотонным меткам, анимация и разрывы при отсутствии данных. MainViewModel очищает снимки и историю при смене ПК, разрыве связи, уходе Activity и после шести секунд без свежих показателей.
- `PCRemoteTheme.kt` — общая тёмная палитра Android, типографика, формы и варианты акцента, согласованные с Windows; MainActivity хранит выбор отдельно в настройках оформления.
- `MainActivity.kt` — Material 3 UI: до сопряжения — подключение и настройки; после сопряжения — главная, система, приложения и «Ещё» в нижней навигации; «Ещё» открывает нижнюю панель с выбором компьютера и настройками; подписи навигации однострочные; закрываемые сообщения об ошибках и результате, экран ожидания подключения, удаление локального сопряжения с подтверждением, подтверждения блокировки, перезагрузки, выключения и принудительного завершения отдельного приложения крестиком в карточке (без массового завершения); список приложений обновляется только через SSE, без кнопки обновления; встроенный ZXing QR scanner.
- `UpdateViewModel.kt` — отдельное состояние обновлений в разделе «Настройки» (доступен до сопряжения), GitHub Releases с поиском последнего стабильного релиза с APK по версии в имени файла (релизы только Windows пропускаются), проверка размера/SHA-256/Android-подписи и системная установка APK. `res/xml/update_paths.xml` ограничивает FileProvider каталогом обновлений в cache.
- `MainViewModel.kt` — StateFlow, поток SSE выбранного компьютера только при активной Activity, переподключение с задержкой 1–10 секунд, многокомпьютерное сопряжение/переключение и синхронизация списка приложений из потока; сопряжение по локальным адресам QR с проверкой TLS/computer id и запасным NSD-поиском (включая старые QR).
- `data/DiscoveryManager.kt` — Android NSD `_pcremote._tcp`, очередь разрешения с отдельными ResolveListener и отсечением устаревших callbacks, активный MulticastLock для Android 10–12, обновление IP только после совпадения computer id; mDNS не считается доказательством идентичности и не заменяет фиксированный адрес из QR (SecurePreferences хранит fixedAddress, старые привязки читаются с false).
- `data/ApiClient.kt` — отменяемый поток SSE с TLS pinning, таймаутом чтения и проверкой computer id; HTTPS с SHA-256 certificate pin, ограниченный кэш TLS socket factory по отпечатку, запрет redirects к ПК, таймауты, bearer token и request id. Проверяет системный маршрут первым, затем прямые Wi-Fi маршруты через health без токена с TLS pin и computer id. Кэш маршрута связан с ПК и состоянием сетей; SSE-переподключение повторяет проверку. POST не повторяются. Ошибки маршрутов передаются в UI через LocalConnectionException. Системные запреты VPN остаются в силе.
- `data/SecurePreferences.kt` — AES-GCM, Android Keystore, последовательные операции и миграция одного старого компьютера в список; ошибки не удаляют данные.
- `data/Models.kt` — локальные модели ПК и приложений.

## API

Префикс `/api/v1`; JSON использует camelCase. Ошибка: `{ code, message, traceId }`. Все команды, кроме health/pair, требуют `Authorization: Bearer <token>`. Опасные POST требуют уникальный `X-Request-Id`.

| Метод и путь | Назначение | Авторизация |
|---|---|---|
| `GET /api/v1/health` | лёгкая проверка доступности | нет |
| `POST /api/v1/pair` | одноразовое сопряжение | QR secret + TLS pin |
| `GET /api/v1/events` | поток состояния сеанса, приложений и мониторинга | token |
| `GET /api/v1/auth/check` | проверка токена | token |
| `POST /api/v1/commands/lock` | блокировка сеанса | token + request id |
| `POST /api/v1/commands/reboot` | перезагрузка | token + request id |
| `POST /api/v1/commands/shutdown` | выключение | token + request id |
| `GET /api/v1/apps` | снимок открытых приложений | token |
| `POST /api/v1/apps/{id}/exit` | обычный запрос приложению на выход | token + request id |
| `POST /api/v1/apps/{id}/terminate` | завершение проверенной группы | token + request id |
| `POST /api/v1/apps/terminate-all` | завершение всех разрешённых групп | token + request id |

## Навигация

| Задача | Файлы или модули |
|---|---|
| Интерфейс Windows | `windows/PCRemote.Windows/MainWindow.xaml`, `windows/PCRemote.Windows/MainWindow.xaml.cs`, `windows/PCRemote.Windows/Services/ThemeService.cs` |
| Интерфейс Android | `android/app/src/main/java/dev/pcremote/app/MainActivity.kt`, `android/app/src/main/java/dev/pcremote/app/PCRemoteTheme.kt`, `android/app/src/main/java/dev/pcremote/app/MainViewModel.kt` |
| Работа с процессами | `windows/PCRemote.Windows/Services/WindowsAppService.cs`, `windows/PCRemote.Windows/Services/CommandService.cs` |
| Авторизация | `windows/PCRemote.Windows/Services/PairingService.cs`, `windows/PCRemote.Windows/Services/SecureStore.cs`, Android `data/ApiClient.kt` и `data/SecurePreferences.kt` |
| HTTP API | `windows/PCRemote.Windows/Services/ServerHost.cs`, `windows/PCRemote.Windows/Models/Contracts.cs`, Android `data/ApiClient.kt` |
| Обнаружение ПК | `windows/PCRemote.Windows/Services/ServerHost.cs`, Android `data/DiscoveryManager.kt` |
| Сборка и проверки | `windows/PCRemote.Windows/PCRemote.Windows.csproj`, `android/build.gradle.kts`, `android/app/build.gradle.kts`, `tests/PCRemote.Checks/Program.cs`, `tests/Test-Android.ps1` |
| Установка и обновления | `packaging/Build-Release.ps1`, `packaging/windows/PCRemote.iss`, Windows `Services/UpdateService.cs`, Android `UpdateViewModel.kt`, `AndroidManifest.xml`, `res/xml/update_paths.xml` |

Android `data/` в таблице находится в `android/app/src/main/java/dev/pcremote/app/data/`.

## Статус реализации

| Возможность | Статус | Проверка |
|---|---|---|
| Структура, AGENTS и документация | Проверено | пути сверены с файлами |
| WPF-интерфейс, тема и трей | Реализовано | Release собран, окно и настройки осмотрены; меню трея вручную |
| Единственный экземпляр и автозапуск | Реализовано | второй процесс завершается, один рабочий экземпляр; галочка выключена по умолчанию; вход в Windows вручную |
| HTTPS API и локальные ограничения | Реализовано | HTTPS и 401/400 проверены локально; граница LAN вручную |
| DNS-SD / Android NSD | Реализовано | нужна общая сеть и телефон |
| QR, TLS pin, токены, отзыв | Реализовано | pairing API, pin, replay, DPAPI/Keystore и отзыв проверены; камера вручную |
| Блокировка, перезагрузка и выключение | Реализовано | системные команды не запускались |
| Список, иконки и завершение приложений | Реализовано | API списка, группировка, выход и завершение тестовых окон; скрытое окно без значка исключено, живой значок добавлен, устаревшая запись исключена; массовое закрытие вручную |
| Android Compose UI и хранение | Реализовано | debug APK/lint; предыдущая одиночная привязка мигрирует; список компьютеров требует ручной проверки |
| Android сеть и восстановление | Реализовано | HTTPS Android→Windows проверен; восстановление сети вручную |
| Установщик и обновления через GitHub Releases | Реализовано | Windows self-contained и подписанный Android release APK собраны, lintRelease пройден; мастер осмотрен до установки, тестовая установка/удаление выполнены; обновление на следующую версию требует проверки при следующем релизе |
| Мониторинг CPU/GPU/RAM/uptime во вкладке «Система» Android | Реализовано | Windows build, Android debug APK/lint, HTTPS/SSE: CPU load, RAM, uptime, обновление и отзыв токена; температуры, несколько физических GPU и Android UI на устройстве требуют ручной проверки |
| Сквозные сценарии MVP | В работе | доступные безопасные тесты пройдены, реальные сеть/камера/команды проверяет пользователь |
