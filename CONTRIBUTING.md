# Участие в разработке KeyCraft

Благодарим за интерес к проекту! Ниже собраны основные правила архитектуры и проверки изменений перед отправкой Pull Request.

## Архитектурные принципы

- **Чистое разделение крейтов:** `crates/core-engine` должен оставаться полностью платформонезависимым (без зависимостей от `windows`, `objc2`, `x11rb` и т.п.). Вся интеграция с ОС живёт в `crates/platform`.
- **Низкая задержка и малый расход памяти:** обработка клавиш в `core-engine` должна укладываться в `< 2 мс`; избегайте тяжёлых зависимостей и лишних аллокаций на горячем пути.
- **Приватность по умолчанию:** не логируйте вводимые символы, заголовки окон и содержимое буфера обмена; сохраняйте принудительную очистку буфера (`zeroize`) и защиту полей паролей.
- **Аккуратный интерфейс:** дизайн строится на CSS Design Tokens (`ui/src/styles/tokens.css`), лаконичных иконках `lucide-svelte` и понятной русскоязычной типографике.

## Локальная проверка перед PR

```powershell
# 1. Проверка типов и сборка фронтенда
cd ui
npm.cmd run check
npm.cmd run build
cd ..

# 2. Линтинг и модульные тесты Rust
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Если вы изменяли частотные словари в `data/wordlists/`, пересоберите встроенные бинарные индексы:

```powershell
cargo run -p keycraft-dict-builder --release
```

## Формат коммитов

Проект использует [Conventional Commits](https://www.conventionalcommits.org/):

- `feat(core): ...`
- `fix(windows): ...`
- `ui(overlay): ...`
- `docs: ...`
- `test(core): ...`

## Поддержка macOS и Linux

Точка расширения для новых платформ — trait `PlatformBackend` в `crates/platform/src/lib.rs`:
- `crates/platform/src/macos/mod.rs` — `CGEventTap`, `AXUIElement`, `IsSecureEventInputEnabled`, `TISSelectInputSource`, `ScreenCaptureKit`.
- `crates/platform/src/linux/mod.rs` — X11 (`XRecord` / `XTest` / `XkbLockGroup` / AT-SPI2) и Wayland (`xdg-desktop-portal`).
