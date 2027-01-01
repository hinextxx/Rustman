<h1 align="center">Rustman</h1>

<p align="center">
  <a href="README.md">English</a> · <a href="README.zh-CN.md">简体中文</a> · <strong>Deutsch</strong>
</p>

<p align="center">
  <strong>Eine native Desktop-App für APIs, Live-Daten und Industriegeräte. Rustman speichert deine Arbeitsbereiche lokal.</strong><br>
  Sende eine Anfrage, simuliere die Gegenstelle und speichere den Ablauf als wiederholbaren Test.
</p>

<p align="center">
  <strong><a href="https://github.com/hinextxx/Rustman/releases/latest">Rustman herunterladen</a></strong> ·
  <a href="#schnellstart">Schnellstart</a> ·
  <a href="#sprache-der-oberfläche">Sprachen</a> ·
  <a href="#funktionen">Funktionen</a> ·
  <a href="#clients-im-überblick">Screenshots</a> ·
  <a href="#unterstützte-protokolle">Protokolle</a> ·
  <a href="docs/examples/README.md">Beispiele</a> ·
  <a href="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml">Builds</a> ·
  <a href="#github-sterne">GitHub-Sterne</a>
</p>

<p align="center">
  <a href="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml"><img alt="Build und Prüfung" src="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/hinextxx/Rustman/releases/latest"><img alt="Aktuelle Version" src="https://img.shields.io/github/v/release/hinextxx/Rustman?style=flat-square&amp;label=release"></a>
  <a href="https://github.com/hinextxx/Rustman/stargazers"><img alt="Sterne auf GitHub" src="https://img.shields.io/github/stars/hinextxx/Rustman?style=flat-square"></a>
  <a href="#schnellstart"><img alt="macOS, Windows und Linux" src="https://img.shields.io/badge/macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-5651b9?style=flat-square"></a>
</p>

<p align="center">
  <a href="rust-toolchain.toml"><img alt="Rust 1.100.0" src="https://img.shields.io/badge/Rust-1.100.0-b84b23?style=flat-square"></a>
  <a href="Cargo.toml"><img alt="GPUI Kit 1.1.0" src="https://img.shields.io/badge/GPUI_Kit-1.1.0-147877?style=flat-square"></a>
  <a href="Cargo.lock"><img alt="GPUI Fast 0.1.24" src="https://img.shields.io/badge/GPUI_Fast-0.1.24-147877?style=flat-square"></a>
  <a href="LICENSE"><img alt="MIT-Lizenz" src="https://img.shields.io/badge/License-MIT-2563ac?style=flat-square"></a>
</p>

[![Gespeicherte REST-Anfrage mit Abfrageparametern für Anlagendaten und formatierter JSON-Antwort mit Status 200 OK](docs/images/rest.png)](docs/images/rest.png)

<p align="center"><em>Vergleiche die Telemetriedaten direkt mit der zugehörigen Anfrage. Alle Screenshots zeigen lokale Beispieldaten.</em></p>

## Funktionen

- **Drei Sprachen.** Wechsle ohne Neustart zwischen Englisch, vereinfachtem Chinesisch und Deutsch. Jeder Arbeitsbereich speichert seine eigene Spracheinstellung.
- **APIs erkunden.** Bearbeite REST-Anfragen, durchsuche ein GraphQL-Schema oder rufe per gRPC-Reflection eine Streaming-Methode auf. Speichere Anfragen in Sammlungen und verwende Umgebungsvariablen, Cookies und Skripte wieder.
- **Datenverkehr verfolgen.** Untersuche WebSocket-Frames, SSE-Ereignisse, Socket.IO-Nachrichten und MQTT-Topics. Dieselbe App unterstützt auch CoAP, direkte TCP- und UDP-Kommunikation und serielle Schnittstellen.
- **Eine Gegenstelle simulieren.** Lege eigene HTTP-Antworten fest, teste ein WebSocket-Echo oder starte eine Modbus-Station mit editierbaren Registern. Clients und Dienste lassen sich unabhängig voneinander konfigurieren, starten und stoppen.
- **Geräte überwachen.** Organisiere Datenpunkte, überwache OPC-UA-Werte und zeichne Trends auf. Mit lokalen Simulatoren kannst du einen Ablauf ausprobieren, bevor du die Hardware anschließt.
- **Tests in der CI wiederholen.** Speichere Prüfbedingungen und Regeln zur Datenextraktion. Führe das Szenario in der App aus und erzeuge mit dem Runner ohne grafische Oberfläche Berichte im JSON- und JUnit-Format.
- **Lokal arbeiten.** Ein eigener Prozess speichert die Daten des Arbeitsbereichs in Turso. Prüfe die Vorschau eines Imports aus cURL, Postman oder OpenAPI oder erstelle eine Sicherung deines Arbeitsbereichs.

## Clients im Überblick

Klicke auf ein Bild, um es in voller Auflösung zu öffnen. Die Beispiele zeigen die native macOS-Oberfläche von Rustman mit lokalen Diensten.

| GraphQL · Schema erkunden | gRPC · Dienste per Reflection entdecken |
| :--- | :--- |
| [![StationOverview-Abfrage, Schemaansicht für QueryRoot und JSON-Antwort](docs/images/graphql-client.png)](docs/images/graphql-client.png) | [![Per Reflection gefundene gRPC-Methode Echo mit JSON-Anfrage und erfolgreicher Antwort](docs/images/grpc-client.png)](docs/images/grpc-client.png) |
| Durchsuche das Schema beim Schreiben der Abfrage und prüfe die zurückgegebenen Felder. | Finde eine Methode, prüfe die Nachricht und sieh dir Antwort, Header und Trailer an. |

| WebSocket · Nachrichten in Echtzeit | Modbus TCP · Datenpunkte und Trends |
| :--- | :--- |
| [![Pumpendruck als JSON und zugehöriges WebSocket-Echo im Protokoll](docs/images/websocket-client.png)](docs/images/websocket-client.png) | [![Modbus-Client mit vier Datenpunkten auf zwei Geräten und drei getrennten Trendkurven](docs/images/modbus-trends.png)](docs/images/modbus-trends.png) |
| Verfolge eine JSON-Nachricht vom Editor bis zum Echo des Servers. | Vergleiche Rohwerte und skalierte Messwerte in separaten Diagrammen für Temperatur, Druck und Geschwindigkeit. |

### Lokale Dienste

| [Netzwerkdienste](docs/local-network-services.md) | [Industriedienste](docs/industrial-local-services.md) |
| :--- | :--- |
| [![HTTP-Dienst mit konfigurierbarer Route auf einem lokalen Loopback-Port](docs/images/services.png)](docs/images/services.png) | [![Modbus-TCP-Simulator mit Datenpunkten für Temperatur, Druck, Bandgeschwindigkeit und Freigabe](docs/images/industrial.png)](docs/images/industrial.png) |
| Konfiguriere Routen und kopiere die Adresse des laufenden Dienstes. | Ändere die Werte einzelner Datenpunkte auf einem simulierten Modbus-TCP-Gerät. |

## Schnellstart

Lade das passende Paket von [GitHub Releases](https://github.com/hinextxx/Rustman/releases) herunter. Vergleiche vor dem Öffnen die SHA-256-Prüfsumme mit dem Eintrag in `SHA256SUMS` aus derselben Version.

| Plattform | Ende des Dateinamens | Installation |
| --- | --- | --- |
| macOS · Apple-Chip | `macos-arm64.dmg` | Öffne das Image, ziehe **Rustman** in den Ordner **Programme** und wirf das Image aus. |
| macOS · Intel | `macos-x86_64.dmg` | Verwende das Intel-Image und folge den gleichen Schritten. |
| Windows · x64 | `windows-x86_64.zip` | Entpacke den gesamten Ordner und starte `rustman.exe`. |
| Linux · x86-64 | `linux-x86_64.tar.gz` | Entpacke den Ordner und starte `./rustman` in einer X11-Sitzung. Das Paket wurde unter Ubuntu 24.04 gebaut. |

Unter **Über diesen Mac** siehst du, ob dein Mac einen Apple-Chip oder einen Intel-Prozessor hat. Prüfe die Datei mit `shasum -a 256 Rustman-*.dmg`. Unter Windows verwendest du in PowerShell `Get-FileHash Rustman-*.zip`, unter Linux `sha256sum Rustman-*.tar.gz`.

Die macOS-App trägt eine Ad-hoc-Signatur und wurde von Apple nicht beglaubigt. Die Archive für Windows und Linux sind unsigniert. Dein Betriebssystem kann den Start blockieren. Lass bei portablen Paketen alle Hilfsprogramme im selben Ordner wie die Hauptanwendung. Für Windows und Linux laufen automatisierte Paket- und Ablaufprüfungen. Die interaktive Bedienung wird bislang nur unter macOS geprüft.

### Softwareupdates

Ab **v0.1.2** kannst du Rustman direkt in der App aktualisieren. Wenn du v0.1.1 oder eine ältere Version verwendest, installiere einmal die neueste stabile Version mit dem passenden Paket aus der Tabelle. Dateien mit den Endungen `.full.tar.gz` und `.delta.tar.gz` sind für das Updateprogramm bestimmt.

Unter **Einstellungen → Allgemein → Softwareupdates** kannst du nach einer stabilen Version suchen oder die Prüfung beim Start für diesen Arbeitsbereich abschalten. Lies die Versionshinweise und wähle **Update herunterladen** und anschließend **Installieren und neu starten**. Rustman prüft die Signatur der Versionsdaten und lädt nach Möglichkeit ein kleineres, passendes Delta. Bei Bedarf lädt die App das vollständige Update. Behalte den Namen `Rustman.app` oder `Rustman` bei und speichere persönliche Dateien außerhalb des Installationsordners. [Anleitung zu Updates und Wiederherstellung auf Englisch](docs/release/software-updates.md)

### Sprache der Oberfläche

Ab **v0.1.1** kannst du über das Zahnrad in der Seitenleiste im ersten Abschnitt die Sprache wählen. Klicke auf die Screenshots, um dieselbe REST-Anfrage in den drei Sprachen zu vergleichen.

| English | 简体中文 | Deutsch |
| :--- | :--- | :--- |
| [![REST editor in English](docs/images/rest-en.png)](docs/images/rest-en.png) | [![简体中文 REST 请求编辑器](docs/images/rest-zh-CN.png)](docs/images/rest-zh-CN.png) | [![REST-Editor auf Deutsch](docs/images/rest-de.png)](docs/images/rest-de.png) |
| Settings → General → Language | 设置 → 常规 → 语言 | Einstellungen → Allgemein → Sprache |

Mit **Systemsprache** wählt Rustman beim Start die erste unterstützte Sprache aus deinen Systemeinstellungen. Gibt es keinen Treffer, verwendet die App Englisch. Anfragen, Skripte, Protokollwerte und gespeicherte Namen bleiben beim Wechsel unverändert. Einige Diagnosemeldungen und Bedienelemente von Drittanbietern sind weiterhin auf Englisch.

### Aus dem Quellcode bauen

Installiere auf dem Mac Xcode mit den Kommandozeilenwerkzeugen, Python 3 und [rustup](https://rustup.rs/). Das Startskript verwendet die im Projekt festgelegte Rust-Toolchain und baut die Desktop-App samt Hintergrundprozessen.

```sh
git clone https://github.com/hinextxx/Rustman.git
cd Rustman
./scripts/rustman/run-dev.sh
```

### Die erste Anfrage senden

Probiere Client und Server direkt auf deinem Mac aus. Du brauchst dafür weder eine externe API noch Zugangsdaten.

1. Öffne **Netzwerkdienste → HTTP**, behalte `127.0.0.1:0` bei und klicke auf **Starten**. Das System wählt einen freien Port.
2. Kopiere die angezeigte Adresse für **Hello**. Erstelle unter **REST** eine **GET**-Anfrage, füge die URL ein und klicke auf **Senden**.
3. Prüfe, ob **200 OK** und `{"message":"Hello from Rustman"}` zurückkommen. Sieh dir die Antwortheader an oder speichere die Anfrage in einer Sammlung.
4. Stoppe anschließend den HTTP-Dienst. Kopiere die neue URL, falls sich der Port beim nächsten Start ändert.

### Ein Szenario wiederholen

Importiere [ci-workflow.json](docs/examples/ci-workflow.json) unter **Sammlungen** als Ablaufpaket. Öffne **Sammlung ausführen**, lade **CI smoke** und klicke auf **Ausführen**. Das Beispiel startet einen eigenen HTTP-Dienst, prüft den Statuscode `201` und einen JSON-Wert und stoppt dann den Dienst. Beide Prüfungen sollten erfolgreich sein.

Den entsprechenden CLI-Befehl findest du im [Beispiel für den Runner ohne grafische Oberfläche](docs/examples/README.md). Es gibt [weitere Beispiele](docs/examples/daily-workflows/README.md) für MQTT, SSE, OPC UA und Modbus.

> [!IMPORTANT]
> Gespeicherte Anfragen, Verlauf, Skripte und Exporte können Zugangsdaten im Klartext enthalten. Nutze für Demos Einmalzugangsdaten und lies vor der Weitergabe von Arbeitsbereichsdaten die [Hinweise zur Speicherung von Zugangsdaten](docs/design/credential-persistence.md).

## Unterstützte Protokolle

Jeder Client kann eine unabhängige Gegenstelle ansprechen. Die letzte Spalte zeigt, welche Dienste sich für lokale Versuche separat in Rustman starten lassen. Die [Funktionsübersicht](docs/capabilities.md) beschreibt Transportwege, Sicherheitsoptionen und Einschränkungen.

| Protokoll | Client | Lokaler Dienst |
| --- | --- | --- |
| HTTP / HTTPS (REST) | Anfragen, Authentifizierung, Skripte, Cookies und Antwortprüfung | Eigene Routen, Antwortfolgen und optional gegenseitige TLS-Authentifizierung |
| GraphQL | Introspektion, Abfragen, Mutationen und Abonnements | Festes Schema mit Abfragen, Mutationen und einem Abonnement |
| gRPC | Reflection oder Import von `.proto`-Dateien, unäre Aufrufe und alle drei Streaming-Varianten | Reflection, Demomethoden und ausgewählte eigene Antworten |
| WebSocket / WSS | Text- und Binärframes, Subprotokolle und Datenverkehrsanalyse | Echo, Push und manuell ausgelöste Ereignisse über WS |
| Server-Sent Events (SSE) | Ereignisfilter und Wiederverbindung | Ereignisstrom und manuell ausgelöste Ereignisse |
| Socket.IO | Namensräume, Ereignisse und Bestätigungen | Ereignisserver und manuell ausgelöste Ereignisse |
| MQTT | Nachrichten veröffentlichen und abonnieren, Nutzdaten und Bestätigungen prüfen | Experimenteller Broker mit eingeschränkter QoS-Unterstützung bei der Zustellung |
| CoAP | Anfragen über UDP, blockweise Übertragung und Observe | Konfigurierbare Ressourcen |
| TCP / UDP | Nutzdaten als Text oder Hexadezimalwerte, begrenztes Empfangsprotokoll | TCP-Listener und UDP-Antwortdienst |
| Serielle Schnittstelle | Rahmenbildung, bytegenaue Übertragung und begrenzte Lesevorgänge | Externe serielle Gegenstelle erforderlich |
| Modbus TCP / RTU | Register, Spulen, Punktlisten, zyklische Abfragen und Trends | Gerätemodelle und dynamische Werte |
| OPC UA | Knoten durchsuchen, Werte lesen und schreiben, Abonnements überwachen | Knoten und simulierte Werte |
| EtherNet/IP · Siemens S7 · Omron FINS · Mitsubishi MC | Protokollspezifische Tags oder Adressen, Punktlisten und ausgewählte Lese- und Schreibvorgänge | Eigener Simulator für jedes Protokoll |
| BACnet/IP | Objekte durchsuchen, Eigenschaften prüfen und Werte überwachen | Objekt- und Eigenschaftsmodell |

### Experimentelle Protokolle

Verwende diese Funktionen nur in einer vertrauenswürdigen Laborumgebung. Ein erfolgreicher Loopback-Test bestätigt lediglich den lokalen Datenaustausch. Prüfe alle benötigten Funktionen mit der vorgesehenen Gegenstelle, bevor du dich auf sie verlässt.

| Experimentelle Funktion | Derzeitiger Umfang |
| --- | --- |
| [NATS](docs/design/nats-core-workspace.md) | Grundlegender Nachrichtenaustausch und ausgewählte JetStream-Operationen mit vorhandenen Ressourcen auf einem externen Broker |
| [Redis](docs/design/redis-debugging.md) | Typisierte Lesezugriffe, PubSub und geprüfte Schreibzugriffe auf einzelne Schlüssel. Verbindung über IP mit TLS, optionalem mTLS und ACL-Zugangsdaten für die aktuelle Sitzung. Anonyme Klartextverbindungen sind in vertrauenswürdigen Netzen möglich. |
| [SNMP](docs/snmp-workflows.md) | Lesezugriffe über numerische OIDs mit v2c, ein schreibgeschützter Agent und eingeschränkte Unterstützung für Traps und Informs |
| [DL/T 645-2007](docs/capabilities.md) | Nur Lesezugriffe über die serielle Schnittstelle oder transparentes TCP sowie lokale Zählersimulation |
| [IEC 104](docs/capabilities.md#iec-104) | Telemetrie und ausdrücklich zu aktivierende Direktbefehle in einer vertrauenswürdigen Laborumgebung. Der Abschluss der Befehlsausführung auf der lokalen Station ist noch ungeprüft. |

## Anleitungen

| Aufgabe | Dokumentation auf Englisch |
| --- | --- |
| In der App zurechtfinden | [Tastenkürzel und Sammlungen](docs/release/desktop-guide.md) · [Verbindungseinstellungen](docs/release/connection-settings.md) |
| Client verbinden oder Dienst starten | [Anleitung für Clients und Dienste](docs/client-service-quickstart.md) · [Lokales HTTP-Beispiel](docs/release/getting-started.md) |
| Industriedaten prüfen | [Punktlisten](docs/industrial-point-lists.md) · [Trends](docs/industrial-trends.md) |
| Abläufe automatisieren | [Ausführungsprofile](docs/design/reusable-workflows.md) · [Szenario-Runner](docs/design/scenario-workflows.md) |
| Arbeitsbereich übertragen | [Sicherung und Wiederherstellung](docs/design/workspace-backup.md) |

<details>
<summary><strong>Architektur und Entwicklung</strong></summary>

Die Desktop-App und der Runner ohne grafische Oberfläche nutzen dieselben Anwendungsdienste. Die App überwacht separate Prozesse für Speicherung, Industriekommunikation, Simulation und Skripte.

| Komponente | Quellcode |
| --- | --- |
| Native Ansichten, Zustand und Darstellung | [Desktop](src/gui) |
| CLI und Einbindung der Ausführungskomponenten | [Runner](rustman-core/apps/rustman-runner) · [Runner-Host](rustman-core/crates/rustman-runner-host) |
| Anwendungsfälle, Sitzungen und Schnittstellen | [Anwendung](rustman-core/crates/rustman-application) · [Protokolllaufzeit](rustman-core/crates/rustman-protocol-runtime) |
| Transportadapter und lokale Dienste | [Netzwerk](rustman-core/crates/rustman-network) · [Simulatoren](rustman-core/crates/rustman-simulator) |
| Industrielle Clients und Simulatoren | [Industrieprotokolle](rustman-iot) |
| Lokale Datenbank und Persistenz | [Speicher](rustman-storage) |

Rufe im Stammverzeichnis des Repositorys die festgeschriebenen Abhängigkeiten ab und starte die Entwicklungsprüfungen.

```sh
bash scripts/rustman/verify-quality.sh fetch
bash scripts/rustman/verify-dev.sh all
```

Der [Entwicklungsleitfaden](docs/development-paths.md) erklärt die gemeinsamen Build-Pfade und die Trennung der Daten. Führe für ein macOS-Paket zuerst `scripts/rustman/build-release.sh` und danach `scripts/rustman/package-macos.sh` aus.

</details>

## GitHub-Sterne

<a href="https://www.star-history.com/?repos=hinextxx%2FRustman&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=hinextxx/Rustman&amp;type=date&amp;theme=dark&amp;legend=top-left">
    <img alt="Entwicklung der GitHub-Sterne von Rustman auf Star History" src="https://api.star-history.com/chart?repos=hinextxx/Rustman&amp;type=date&amp;legend=top-left" width="100%">
  </picture>
</a>

## Danksagung

**Inspiriert von [Hoppscotch](https://github.com/hoppscotch/hoppscotch).** Wir danken dem Hoppscotch-Team und allen Mitwirkenden. Ihr Anfrageeditor und die Abläufe für API-Tests haben die Gestaltung der Desktop-Oberfläche von Rustman geprägt.

## Lizenz und Urheberhinweise

Rustman basiert auf [ATAC](https://github.com/Julien-cpsn/ATAC) von Julien Caposiena und weiteren Mitwirkenden. Der ursprüngliche Urheberrechtshinweis und die MIT-Lizenz sind in [LICENSE](LICENSE) erhalten. Für Komponenten von Drittanbietern gelten die jeweiligen Lizenzen und Hinweise. Siehe die [Hinweise zu Industrieprotokollen](rustman-iot/THIRD_PARTY_NOTICES.md) und das [Verzeichnis der Abhängigkeiten](docs/design/dependency-maintenance.md).
