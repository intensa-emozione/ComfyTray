# Заряд периферии в ComfyTray 3.8

## Bluetooth

Если Windows показывает заряд устройства или устройство отвечает через стандартную службу Bluetooth LE Battery Service, ComfyTray использует этот процент. Марка устройства значения не имеет. При наличии только одного общего показания для наушников панель показывает его. Для некоторых моделей с отдельными значениями левого и правого наушника USB-приёмник показывает меньший из доступных уровней.

## USB-приёмники и кабели

Ниже приведены семейства устройств. Поддержка конкретной ревизии зависит от USB VID/PID, HID-коллекции и прошивки. Для фирменного запроса ComfyTray сверяет их с реестром моделей. Многие беспроводные модели передают заряд и при подключении по кабелю. Способ подключения учитывается отдельно для каждой модели.

| Категория | Производитель | Модели и семейства |
| --- | --- | --- |
| Наушники | SteelSeries | Arctis 7+, 7P+, 7X+, Nova 3P/3X, Nova 5/5X, Nova 7/7P/7X, Nova 7 Gen 2, GameBuds |
| Наушники | Corsair | Модели Void и HS70 с приёмником, использующим статусный отчёт 64 |
| Наушники | HyperX | Cloud Alpha, Cloud Alpha 2, Cloud II (приёмники HP), Cloud II Core, Cloud III, Cloud III S, Cloud Stinger 2 Wireless |
| Наушники | Sony | INZONE H5, H9 II и INZONE Buds |
| Наушники | Razer | BlackShark V2 HyperSpeed, Kraken V4, Kraken V4 Pro, Kraken Kitty V3 Pro |
| Наушники | ASUS | ROG Pelta и ROG Delta II |
| Наушники | MCHOSE, FIFINE, ATK, MOONDROP | MCHOSE X9, FIFINE HT6, ATK N9 V2 Pro/Ultra/Ultimate, MOONDROP GM01 Pro |
| Мыши | Razer | Модели серий Basilisk, Cobra, DeathAdder, Lancehead, Mamba, Naga, Orochi, Pro Click и Viper. Также Atheris, Ouroboros и совместимый HyperPolling Wireless Dongle |
| Мыши | HyperX | Pulsefire Haste 2 Wireless, Haste 2 Core Wireless и Haste 2 Mini |
| Мыши | Pulsar, MSI, Akko | Pulsar X2 V3 и X2 V3 eS и совместимые приёмники, MSI VERSA 300 ELITE Wireless и CLUTCH GM31 Lightweight Wireless, Akko V9 Dash Pro и Dash V9 Ultra |
| Мыши | Keychron | Модели 8K с поддерживаемыми VID/PID при подключении по кабелю |
| Клавиатуры | Razer | DeathStalker V2 Pro и Pro TKL, BlackWidow V3 Pro и V3 Mini HyperSpeed, BlackWidow V4 Mini/TKL HyperSpeed и V4 Low-Profile HyperSpeed, Pro Type Ultra и Pro Type Ergo |
| Клавиатуры | SteelSeries, CHERRY | Apex Pro TKL Wireless Gen 3, CHERRY MX 3.0S Wireless и PIXIU 75 |
| Клавиатуры | NuPhy, Attack Shark, AJAZZ | NuPhy WH80 по USB, Attack Shark X98 и AJAZZ AK820 Max Plus по USB или через совместимый приёмник Semico |
| Наушники, мыши, клавиатуры | Logitech | Существующая поддержка PRO X 2 LIGHTSPEED и HID++ на совместимых приёмниках Unifying, Bolt и LIGHTSPEED |
| Мыши, клавиатуры | ATK и Rongyuan | Существующая поддержка ATK 373B:11D9 и приёмника клавиатуры 3151:5038 |

У других USB-устройств панель ищет стандартное поле HID Battery Strength (страница 06, usage 20) в доступном для чтения feature report. Если приёмник не передаёт заряд, живое показание недоступно. Устаревший уровень из кэша отмечается в подсказке. У некоторых Arctis шкала ступенчатая. Панель показывает её с шагом в 25 процентных пунктов.

Все запросы предназначены для чтения состояния. Сборка не устанавливает фирменные программы и не меняет сопряжение, подсветку, громкость или прошивку. Обработчики проверены на тестовых HID-ответах. Физическая совместимость каждой ревизии зависит от устройства и прошивки.

## Источники и идентификаторы

- [Реестр USB-моделей и коллекций ComfyTray](../native/src/battery/usb.rs) и [реестр Razer](../native/src/battery/razer.rs)
- [BatteryTray, версия источников 6df64dd](https://github.com/qu1ncky/BatteryTray/tree/6df64dd78ea3ed1946df2b3115587c4d0e889b13/src/providers), таблицы USB-идентификаторов и описание протоколов
- [OpenRazer](https://github.com/openrazer/openrazer), исходное описание чтения заряда мышей и клавиатур Razer
- [HeadsetControl](https://github.com/Sapd/HeadsetControl), идентификаторы и поведение ряда USB-гарнитур
- [Wireless Device Battery Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/blob/main/docs/nuphy.md), формат запроса и ответа NuPhy WH80
- [Microsoft Learn, HidD_GetFeature](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidsdi/nf-hidsdi-hidd_getfeature), чтение feature reports через Windows HID API
