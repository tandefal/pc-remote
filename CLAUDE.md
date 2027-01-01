@AGENTS.md
@docs/PROJECT_MAP.md

# Особенности Claude Code

Правила проекта и карта подключены выше. Здесь только то, что касается работы Claude Code.

- Rust на компьютер не ставить, собирать в контейнере. Он стартует почти минуту, поэтому на время работы держать один, а в конце удалить (`docker rm -f pc-remote-dev`):

  ```bash
  MSYS_NO_PATHCONV=1 docker run -d --name pc-remote-dev --pull never -v "$(pwd -W):/work" -v rust-rustup:/usr/local/rustup -v musichub-cargo:/usr/local/cargo/registry -v musichub-xwin:/root/.cache -v pc-remote-target:/target -e CARGO_TARGET_DIR=/target -e RUSTUP_TOOLCHAIN=stable -e CARGO_PROFILE_DEV_DEBUG=0 -w /work/windows messense/cargo-xwin:0.25.0 sleep infinity
  docker exec pc-remote-dev cargo xwin build --target x86_64-pc-windows-msvc
  ```

- Тесты собираются в контейнере (`cargo xwin test --no-run`), а запускаются на самой Windows: им нужны DPAPI, видеокарта и рабочий стол. Wine их не заменяет. Готовый файл искать в `/target/x86_64-pc-windows-msvc/debug` по имени `PCRemote-*.exe`.
- Интерфейс проверять глазами: собрать с `--features demo`, запустить `PCRemote.exe <папка>` и посмотреть снимки. Демо не открывает сеть и не трогает настоящие настройки.
- Готовый `PCRemote.exe` на компьютере пользователя без предупреждения не запускать: он слушает сеть, и Windows покажет запрос брандмауэра.
- Коммитить, отправлять и публиковать релизы только по прямой просьбе.
