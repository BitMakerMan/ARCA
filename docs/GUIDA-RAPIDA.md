# Guida rapida in italiano

Questa guida porta da zero ad Arca **0.7.1** su Windows. Arca è un archivio
locale per modelli, dataset e repository Git: parte vuoto e mostra solo ciò che
decidi di aggiungere.

> [!WARNING]
> Arca è pre-1.0 e non è pronto per la produzione. Tieni un backup e prova gli
> aggiornamenti prima di usarlo su dati importanti. La condivisione P2P è
> sperimentale: **lasciala spenta**.

- Pagina delle release: <https://github.com/arca-localhub/ARCA/releases/latest>
- Guida Linux e Raspberry Pi: [INSTALL-LINUX.md](INSTALL-LINUX.md)
- Configurazione completa: [CONFIGURATION.md](CONFIGURATION.md)

Tieni spenta la scheda **Sharing**: la condivisione P2P è sperimentale e non
serve per catalogo, download o file locali.

## 1. Scarica e verifica l'archivio

Dalla pagina delle release scarica questi due file:

- `arcad-0.7.1-x86_64-pc-windows-msvc.zip`
- `arcad-0.7.1-x86_64-pc-windows-msvc.zip.sha256`

Apri PowerShell nella cartella dei download e verifica l'hash **prima** di
estrarre o avviare qualsiasi cosa:

```powershell
$zip = "arcad-0.7.1-x86_64-pc-windows-msvc.zip"
$expected = (Get-Content "$zip.sha256" -Raw).Split()[0].ToLower()
$actual = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
if ($actual -ne $expected) { throw "Hash non corrispondente: non avviare il file." }
"Hash verificato: $actual"
```

Se l'hash non coincide, non avviare il file: eliminalo, scaricalo di nuovo dalla
release ufficiale e ripeti il controllo. Non aggirare il problema disattivando
antivirus o SmartScreen.

Estrai in una cartella dedicata, ad esempio `C:\Arca`:

```powershell
Expand-Archive -Path .\arcad-0.7.1-x86_64-pc-windows-msvc.zip -DestinationPath C:\Arca
```

Dentro `C:\Arca` deve esserci `arcad.exe`. Se Windows non ti permette di
creare una cartella in `C:\`, usa una cartella nel tuo profilo, ad esempio
`$env:USERPROFILE\Arca`, e sostituisci quel percorso nei comandi e nei passaggi
seguenti.

## 2. Primo avvio

Fai doppio clic su `C:\Arca\arcad.exe`. Al primo avvio Arca crea:

```text
C:\Arca\
  arcad.exe
  config\arca.toml
  config\state\
  archivio\manifest.json
```

La finestra nera è il server: **lasciala aperta** mentre usi Arca. Il programma
stampa l'indirizzo da aprire, di solito:

```text
http://127.0.0.1:8080
```

Se la porta 8080 è già occupata, il launcher prova la successiva e stampa
l'indirizzo effettivo, ad esempio `http://127.0.0.1:8081`. Apri quello.

Per fermare Arca chiudi la finestra o premi `Ctrl+C`. Non avviare una seconda
copia con la stessa configurazione: Arca rifiuta il secondo processo per non
far sovrapporre download e modifiche.

### Se compare SmartScreen

L'eseguibile **non è firmato digitalmente**. È normale che Windows mostri un
avviso SmartScreen. Prima di continuare:

1. verifica che l'hash SHA-256 coincida, come sopra;
2. solo se coincide, scegli **Ulteriori informazioni** e poi **Esegui comunque**;
3. se l'hash non coincide, non avviare il file.

Non disattivare SmartScreen, il firewall o l'antivirus per far passare il file.
Se l'antivirus mette in quarantena il file, controlla l'hash e scarica di nuovo
dalla release ufficiale.

## 3. Scarica un modello piccolo

Apri l'indirizzo mostrato dal server e vai in **Amministrazione**. Sul tuo PC
l'accesso admin è locale e non richiede token.

1. Apri **Download**.
2. Nel campo **Source** incolla:
   `https://huggingface.co/hf-internal-testing/tiny-random-bert/tree/main`
3. Premi **Review & add**.
4. Controlla l'anteprima: repository, id, cartella di destinazione e dimensione.
5. Premi **Add & download**.

Il modello di prova è minuscolo (circa 540 KB) e serve solo a verificare il
percorso completo. Per un modello reale scegli quello che ti interessa, purché
la licenza e i termini d'uso lo permettano.

Segui il job in **Jobs & queue**. Quando il job è `done`, nella scheda
**Catalogo** l'elemento deve mostrare **COMPLETATO** (in inglese,
**COMPLETED**). Il significato è preciso:

- una voce nel manifest senza lock è solo **pianificata**;
- il lock viene scritto solo dopo che tutti i file sono stati scaricati e
  verificati con SHA-256;
- solo allora l'elemento è **completo** e può essere servito.

Non spostare o rinominare a mano i file dentro `archivio`: il manifest e i lock
sono il contratto dell'archivio.

## 4. Usare Arca da un altro PC della rete

Arca parla **HTTP semplice**. Va bene su una rete locale fiduciata, non su
Internet. Non fare port forwarding dal router e non esporre Arca su Wi-Fi
pubbliche o reti guest.

### 4.1 Ferma Arca e genera due token diversi

Chiudi Arca con `Ctrl+C`. In PowerShell genera due valori casuali, uno per il
runner e uno per l'admin:

```powershell
[guid]::NewGuid().ToString('N') + [guid]::NewGuid().ToString('N')
[guid]::NewGuid().ToString('N') + [guid]::NewGuid().ToString('N')
```

Ogni riga produce 64 caratteri esadecimali. Non riutilizzare lo stesso valore
per i due ruoli.

### 4.2 Modifica `config\arca.toml`

Apri `C:\Arca\config\arca.toml` con un editor di testo e imposta:

```toml
[server]
bind = "0.0.0.0:8080"
token = "TOKEN_RUNNER"

[admin]
token = "TOKEN_ADMIN"
```

Sostituisci `TOKEN_RUNNER` e `TOKEN_ADMIN` con i due valori generati. Salva e
riavvia `arcad.exe`.

La console mostra due indirizzi:

```text
Open in browser:  http://0.0.0.0:8080
Network:          http://IP-DEL-SERVER:8080
```

Nel browser usa l'indirizzo **Network** con l'IP del PC che esegue Arca, non
`0.0.0.0`. Se il PC ha più schede di rete, scegli l'IP della rete locale
corretta.

### 4.3 Apri solo la rete privata nel firewall

Al primo avvio Windows può chiedere il permesso. Consenti `arcad.exe` **solo
sulla rete privata**, non su quella pubblica. Se la richiesta non compare:

1. apri **Sicurezza di Windows** > **Firewall e protezione rete**;
2. scegli **Consenti un'app attraverso il firewall**;
3. premi **Modifica impostazioni** > **Consenti un'altra app**;
4. seleziona `C:\Arca\arcad.exe`;
5. metti la spunta solo su **Privato** e salva.

Se la rete è classificata come **Pubblica**, Windows blocca le connessioni in
ingresso. Passala a **Privata** solo se è la tua rete di casa o un ufficio
fidato. Non disattivare il firewall e non aprire la porta sul router.

### 4.4 Dall'altro PC

Apri:

```text
http://IP-DEL-SERVER:8080
```

Sostituisci l'IP con quello stampato dal server. La pagina pubblica chiede il
**token runner**. La console **Amministrazione** (`/#admin`) chiede anche il
**token admin**: quando entrambi i token sono attivi, le richieste admin devono
portare entrambi. I runner non devono mai ricevere il token admin.

Per un controllo rapido dal PC server o da un altro PC:

```powershell
Invoke-RestMethod "http://IP-DEL-SERVER:8080/health"
```

La risposta deve contenere `"status": "ok"` e la versione `0.7.1`. Se dal PC
server funziona e dall'altro no, il problema è quasi sempre firewall, rete
classificata come pubblica o isolamento client sulla Wi-Fi.

## 5. Prelevare un bundle Ollama

### Aggiungere un modello Ollama ad Arca

Prima di prelevare un bundle, l'archivio deve contenerlo. Puoi aggiungerlo
dall'interfaccia. Ho provato questi passaggi con Arca 0.7.1 e `smollm:135m`,
un modello da circa 92 MB.

1. Apri `http://127.0.0.1:8080`, scegli **Download** e la scheda
   **Aggiungi e scarica**.
2. Nel campo **Origine** incolla
   `https://ollama.com/library/smollm:135m`. Lascia **Volume** su `archivio` e
   **Tipo** su **Rilevamento automatico**.
3. Premi Tab o clicca fuori dal campo. In **ID elemento** compare `smollm`; apri
   **Campi avanzati** e controlla che **Revisione** sia `135m`.
4. Premi **Rivedi e aggiungi**. Controlla **Rivedi il nuovo elemento**:
   repository `ollama://library/smollm`, licenza `Apache-2.0`, circa 92 MB.
5. Premi **Aggiungi e scarica**. Il job scarica e verifica i sei file. Quando la
   scheda nel catalogo mostra **COMPLETATO**, il bundle è pronto.
6. Apri la voce `smollm` nel catalogo. L'ID è il titolo `smollm`; il tag è
   **Identità** > **Revisione**, cioè `135m`.

Nei comandi seguenti usa quindi `arca://smollm` e `arca/smollm:135m`: l'ID va
dopo `arca://`, il tag dopo i due punti. Se il tuo modello ha un nome o un tag
diverso, leggi gli stessi due valori nella sua scheda.

I comandi che seguono funzionano solo se l'archivio contiene già un bundle
Ollama **completo**. Nell'esempio uso `smollm` con tag `135m`, lo stesso modello
da circa 92 MB che ho provato con Arca 0.7.1.

### Con `arcad runner pull` (consigliato con il token)

Sul PC runner, dalla cartella che contiene `arcad.exe`:

```powershell
.\arcad.exe runner pull arca://smollm `
  --server http://IP-DEL-SERVER:8080 `
  --token "TOKEN_RUNNER"
```

Sostituisci `IP-DEL-SERVER` con l'indirizzo del PC che esegue Arca. Il client
legge l'API pubblica, verifica ogni blob contro il lock, riusa i blob già
presenti e scrive il manifest per ultimo. Con `--dry-run` mostra il piano senza
scrivere; con `--json` stampa un report leggibile da uno script.

Poi:

```powershell
ollama run arca/smollm:135m
```

Il nome esatto viene stampato dal comando (`Run: ...`).

### Con `ollama pull --insecure`

Serve Ollama 0.40.25 o compatibile. Funziona **solo se Arca non ha il token
runner attivo**, oppure se metti davanti ad Arca un reverse proxy che aggiunge
l'header. Ollama 0.40.25 non ha un'opzione documentata per inviare un token
statico a un registry personalizzato.

```powershell
ollama pull --insecure IP-DEL-SERVER:8080/arca/smollm:135m
ollama run IP-DEL-SERVER:8080/arca/smollm:135m
```

Se Arca ha un token runner, questo comando riceve `401 Unauthorized`: è il
comportamento previsto. Usa `arcad runner pull --token`, non togliere il token
solo per far funzionare `ollama pull`.

Vedi [RUNNER.md](RUNNER.md) e [OCI.md](OCI.md) per i dettagli.

## 6. Linux e Raspberry Pi

Linux e Raspberry Pi usano un servizio systemd e un utente dedicato `arca`.
Segui la guida completa: [INSTALL-LINUX.md](INSTALL-LINUX.md).

Punti essenziali:

- usa Raspberry Pi OS **64-bit** (Bookworm o successivo) e un Pi 4 o superiore
  per un archivio da 10 TB;
- usa un alimentatore adeguato e un box USB 3.0 alimentato;
- l'installer verifica il checksum, crea `/etc/arca/arca.toml`, `/var/lib/arca`
  e l'unità `arcad.service`;
- il servizio non parte se il disco dell'archivio non è montato.

**La prova su un Raspberry Pi reale con disco da 10 TB, interruzione di
alimentazione, restore e soak test di 72 ore non è ancora stata fatta.** Il
binario aarch64 viene compilato e provato in CI, ma questo non sostituisce la
prova hardware. Tieni i backup.

## 7. Problemi comuni

| Sintomo | Cosa controllare |
|---|---|
| La porta 8080 è occupata | Il launcher sceglie la porta successiva e la stampa. Apri l'indirizzo mostrato. Con `serve` esplicito il conflitto è un errore. |
| SmartScreen blocca l'exe | Verifica l'hash. Se coincide, **Ulteriori informazioni** > **Esegui comunque**. Se non coincide, non avviarlo. |
| Dall'altro PC non si apre la pagina | Stesso Wi-Fi/LAN, IP corretto, rete **Privata**, regola firewall solo su Privato. Controlla che il server stampi `Network: http://...`. |
| `401 Unauthorized` | Manca il token runner. Nell'admin servono **runner + admin**. Riavvia Arca dopo aver cambiato i token nel TOML. |
| L'admin non si apre | Con bind non-loopback serve un token admin. Senza token l'admin è disabilitato. |
| Un download resta fermo | Apri **Jobs & queue**, leggi il log, controlla spazio libero e rete. Un job può essere ripreso; non copiare file a metà. |
| Un elemento non è completo | Nel catalogo deve comparire **COMPLETATO**. Se c'è solo la voce nel manifest, il download o la verifica non sono finiti. |
| Il disco sparisce o ci sono errori I/O | Ferma Arca, controlla cavi e alimentazione, poi il filesystem. Su Linux vedi [INSTALL-LINUX.md](INSTALL-LINUX.md). |
| Raspberry a 32 bit | Non è supportato. Installa Raspberry Pi OS 64-bit. |
| P2P | Lascialo spento. La condivisione è sperimentale e non serve per catalogo, download o file locali. |

## 8. Dove segnalare un problema

Per un bug normale apri una issue con il modello **Bug report**:

<https://github.com/arca-localhub/ARCA/issues/new?template=bug_report.yml>

Inserisci:

- versione (`arcad.exe --version`);
- sistema operativo, ad esempio Windows 11 o Raspberry Pi OS 64-bit;
- tipo di installazione: portable Windows, installer Linux o compilato dai
  sorgenti;
- passi per riprodurre, risultato atteso e risultato reale;
- configurazione TOML rilevante, **senza token, percorsi personali o dati
  sensibili**.

Puoi scrivere la segnalazione in italiano o in inglese.

Per una vulnerabilità **non aprire una issue pubblica**: segui
[SECURITY.md](../SECURITY.md) e usa il canale privato. Se il modulo di
segnalazione privata di GitHub non è disponibile, contatta direttamente i
maintainer del repository.

## 9. Rimuovere Arca

### Windows (versione portable)

Non esiste un installer o un programma di disinstallazione Windows: Arca è una
cartella portable.

1. Ferma il server con `Ctrl+C` e chiudi la finestra.
2. Se vuoi conservare i modelli, copia o sposta `C:\Arca\archivio` e `C:\Arca\config`
   da un'altra parte.
3. Elimina `C:\Arca`. **Questo cancella anche l'archivio**, non solo il
   programma.
4. Rimuovi la regola firewall per `arcad.exe`, se l'avevi creata.
5. Elimina l'eventuale collegamento sul desktop.

Non serve pulire il registro di Windows. Se hai creato manualmente un servizio,
rimuovilo con gli strumenti di Windows.

### Linux

Il comando dipende da come hai installato:

- **Bundle della release:** dalla cartella estratta `arca-install-0.7.1`, esegui
  `sudo ./uninstall.sh`.
- **Checkout dei sorgenti:** esegui `sudo ./packaging/linux/uninstall.sh`.

Lo script ferma e disabilita il servizio e rimuove binario e unità, ma conserva
configurazione, stato e archivio. Per rimuovere anche i file piccoli di
configurazione e stato, aggiungi le due variabili al comando giusto, ad esempio
dal bundle:

```console
sudo env ARCA_PURGE_CONFIG=1 ARCA_PURGE_STATE=1 ./uninstall.sh
```

L'archivio non viene mai rimosso automaticamente. Dettagli in
[INSTALL-LINUX.md](INSTALL-LINUX.md#9-uninstall).

## Checklist finale

- [ ] hash SHA-256 del file scaricato verificato;
- [ ] `arcad.exe` avviato da una cartella dedicata;
- [ ] indirizzo del server aperto nel browser;
- [ ] primo modello scaricato e mostrato come **COMPLETATO**;
- [ ] token runner e admin diversi, se usi la rete;
- [ ] firewall solo su rete **Privata**, nessun port forwarding;
- [ ] P2P spento;
- [ ] backup di `config` e `archivio` prima di modifiche importanti.
