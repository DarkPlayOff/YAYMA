# <img src="src/assets/icons/logo.svg" width="48" align="middle" alt="YAYMA" /> YAYMA (Yet Another Yandex Music App)

![License](https://img.shields.io/github/license/DarkPlayOff/YAYMA)
![Release](https://img.shields.io/github/v/release/DarkPlayOff/YAYMA)
![Downloads](https://img.shields.io/github/downloads/DarkPlayOff/YAYMA/total)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20Android-lightgrey)
[![Ask DeepWiki](https://deepwiki.com/badge.svg)](https://deepwiki.com/DarkPlayOff/YAYMA)

Альтернативный клиент для Яндекс Музыки

<table>
  <tr>
    <td align="center"><img src="docs/screenshots/ui_home.webp" width="280" alt="Главный экран"/></td>
    <td align="center"><img src="docs/screenshots/ui_search.webp" width="280" alt="Поиск"/></td>
    <td align="center"><img src="docs/screenshots/ui_artist.webp" width="280" alt="Страница исполнителя"/></td>
  </tr>
</table>

## Предупреждение

**YAYMA** - неофициальный клиент для личного использования, основан на [YaMusic](https://github.com/yamusic/yamusic). Он не связан с «Яндексом» и **не одобрен** им; названия и товарные знаки принадлежат их владельцам. Используется API, не предназначенное для публичного использования, поэтому за соблюдение правил сервиса и риск блокировки аккаунта отвечаете вы. Проект написан с помощью ИИ.

## Возможности

- **Приватность**: никакой аналитики не нужной для музыки
- **Тексты песен**: несколько источников (LrcLib, LrcMux, BetterLyrics), включая пословную синхронизацию
- **Интеграция с системой**: управление из панели задач Windows, Discord Rich Presence, глобальные горячие клавиши
- **Совместное прослушивание**: комнаты с кодом, ведущий задаёт трек и позицию. Нужен сервер из [server](server/README.md) и сборка с `--dart-define=YAYMA_ROOM_SERVER=wss://…/ws`

## Благодарности ❤️

- [Vyfor](https://github.com/vyfor) — за исходный TUI-клиент [YaMusic](https://github.com/yamusic/yamusic) и библиотеку [yandex-music-rs](https://github.com/vyfor/yandex-music-rs) для работы с API Яндекса
- [LrcLib](https://lrclib.net), [LrcMux](https://lrcmux.dev), [BetterLyrics](https://github.com/better-lyrics/better-lyrics) — за базы текстов песен
- [Metrolist](https://github.com/MetrolistGroup/Metrolist) — за референс полноэкранного режима текстов

## Лицензия

Проект распространяется под лицензией [GPL-3.0](LICENSE).
