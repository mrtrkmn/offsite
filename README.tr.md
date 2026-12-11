<p align="center">
  <img src="docs/assets/banner.png" alt="Offsite: Mac klasörleri ve iPhone yedekleri Google Drive'da ve harici disklerde" width="100%">
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="#kurulum">Kurulum</a> ·
  <a href="#hızlı-başlangıç">Hızlı başlangıç</a> ·
  <a href="CONTRIBUTING.md">Katkı</a>
</p>

Offsite, seçtiğin Mac klasörlerini ve iPhone'unun şifreli yedeğini (WhatsApp
dahil) Google Drive'da ve harici disklerde tutar. Asıl iş `offsite` adlı
komut satırı programında. Menü çubuğundaki küçük uygulama yalnızca bu programı
çalıştırır ve söylediklerini gösterir.

- **Google Drive**'a her klasörün okunabilir bir kopyası gider. Değiştirdiğin
  ya da sildiğin dosyalar orada tarihli bir geçmiş klasörüne taşınır ve 30 gün
  saklanır.
- **Harici disklere** şifreli bir yedek gider. Eski sürümler de durur: son bir
  günün her saati, son bir ayın her günü, son bir yılın her ayı. Google Drive'a
  ulaşılamadığında işe yarar.
- **iPhone**, Finder'ın yaptığı gibi yedeklenir. Yedeği telefonun kendisi
  şifreler. Bu yedek iki hedefe de gönderilir.

Ulaşılamayan bir hedef (internet yok, disk takılı değil) atlanır ve bir sonraki
çalıştırmada eksikler tamamlanır. Bu bir hata sayılmaz.

<p align="center">
  <img src="docs/screenshots/panel-light-tr.png" alt="Menü çubuğu paneli" width="340">
  &nbsp;&nbsp;
  <img src="docs/screenshots/panel-progress-light-tr.png" alt="Yedekleme sırasında panel" width="340">
</p>

## Durum

Offsite **erken aşamada**. Yazarı kendisi kullanıyor, henüz bir sürüm
yayımlanmadı. Gerçek ortamda denenenler:

| Bölüm | Durum |
|---|---|
| Rust motoru | 151 otomatik test. Bir kısmı gerçek `rclone` ve `restic` programlarıyla çalışır |
| Google Drive | Gerçek bir Google hesabında denendi: giriş, yükleme, geçmiş, geri yükleme, kilitli klasörler |
| Harici disk | Gerçek bir USB diskte denendi: iki sürüm, son sürümü ve daha eskisini geri yükleme, diski çıkarıp takınca eksikleri tamamlama |
| Saatlik ve disk takılınca çalışma | `launchd` üzerinden denendi |
| Menü çubuğu uygulaması | Derleniyor, açılıp kapanıyor. Mantığı 14 testle sınanıyor. Henüz elle tıklanarak denenmedi |
| iPhone yedeği | Yazıldı, **henüz gerçek bir iPhone'da denenmedi** |
| Okunabilir WhatsApp arşivi | Yazıldı, **henüz gerçek bir yedekte denenmedi** |

Şimdilik hiçbir şeyin tek kopyasını Offsite'a emanet etme.

## Kurulum

**İndir**

Son sürümü [Releases sayfasından](https://github.com/mrtrkmn/offsite/releases/latest)
indir:

- `Offsite-<sürüm>-macos.zip`: menü çubuğu uygulaması. Developer ID ile
  imzalı, Apple noterlemesinden geçmiş. Zip'i aç, `Offsite.app`'i
  `/Applications` klasörüne taşı. Motor uygulamanın içinde.
- `offsite-<sürüm>-macos-universal.tar.gz`: yalnızca komut satırı programı.

İkisi de macOS 14 ya da üstünde, Apple silicon ve Intel Mac'lerde çalışır.
Google Drive için [rclone](https://rclone.org) da gerekir: `brew install rclone`.

Uygulama 0.3.0'dan sonra kendini günceller: günde bir kez yeni sürüm arar ve
kurmadan önce sorar. 0.2.x kullanıyorsan 0.3.0'ı bir kez elle indir. Uygulama
Türkçe ve İngilizce konuşur, Mac'in diline uyar.

**Kaynaktan derle**


**Gerekenler:** macOS 14 ya da üstü, Google Drive için
[rclone](https://rclone.org) (`brew install rclone`), güncel bir Rust
(`brew install rust`), menü çubuğu uygulaması için Xcode. Disk yedeklerini
Offsite olmadan açmak istersen `restic` de kur (`brew install restic`).

```bash
git clone https://github.com/mrtrkmn/offsite.git
cd offsite
cargo build --release
```

Program `target/release/offsite` yolunda. `PATH` üzerindeki bir klasöre
kopyala, örneğin `cp target/release/offsite /usr/local/bin/`.

Menü çubuğu uygulaması için:

```bash
xcodebuild -project app/Offsite.xcodeproj -scheme Offsite -configuration Release -derivedDataPath app/build \
  CODE_SIGN_IDENTITY=- DEVELOPMENT_TEAM= OTHER_CODE_SIGN_FLAGS= ENABLE_HARDENED_RUNTIME=NO build
```

Uygulama `app/build/Build/Products/Release/Offsite.app` yolunda oluşur. Onu
`/Applications` klasörüne taşı. Motor uygulamanın içine
(`Contents/Helpers/offsite`) yerleştirilir. Kendi geliştirici kimliğinle
imzalamak için Xcode'da takımını seç. Sabit bir imza olmazsa macOS her
derlemeden sonra anahtar zinciri iznini yeniden sorar ve zamanlanmış
çalıştırmalar bu soruyu yanıtlayamaz.

**Mac App Store**

Mac App Store sürümü hazırlanıyor. Klasörleri Google Drive'a ve harici disklere
yedekler, eski sürümleri ve kilitli klasörleri korur, yeni bir Mac'te yedekleri
bulup geri yükler. iPhone yedeği ve komut satırı aracı bu sürümde yok. Uygulama
açıkken saatte bir yedek alır ve girişte açılıp açılmayacağını bir kez sorar.
Google'a kendi istemcisiyle girer. Yedeklerini Drive'da ayrı bir "Offsite"
klasöründe, disklerde de `offsite-appstore` adlı klasörde tutar.

İki sürüm aynı Mac'te birlikte çalışamaz. App Store sürümüne geçmeden önce
Offsite'ın ayarlarında **Her saat ve bir disk takıldığında eşzamanla**
seçeneğini kapat (ya da `offsite schedule remove` komutunu çalıştır). Sonra
Offsite'tan çık ve uygulamayı Çöp Sepeti'ne taşı. App Store sürümü bu sürümün
yedeklerini göremez (Google ona yalnızca kendi yüklediği dosyaları gösterir).
Bu yüzden ilk yedekte her şeyi baştan yükler, Drive'da da bir o kadar boş yer
ister. Bu sürümle alınan yedekler yerinde kalır. Onları rclone ile ya da App
Store sürümünün kurulu olmadığı bir Mac'te bu sürümle geri yükleyebilirsin.
Ayrıntılar [destek sayfasında](https://offsite.mrturkmen.com/support/).

## Hızlı başlangıç

```bash
offsite login --folder macOS              # Google girişi. Her şey Drive'daki "macOS" klasörüne gider
offsite folder add --dry-run ~/Documents  # önce bak, hiçbir şey eklenmez
offsite folder add ~/Documents
offsite sync                              # ilk yedek
offsite drive add /Volumes/DiskAdi        # isteğe bağlı: harici disk, parola sorar
offsite schedule install                  # her saat ve disk takıldığında
```

Uygulamada aynı adımlar birer düğme. Paneldeki bir klasöre tıklarsan oradan
neyin yedeklendiğini görürsün. İmleci bir dosyanın üstünde tutarsan panelin
yanında önizlemesi açılır.

## Klasörler

**İlk yedekten önce bak.** `folder add --dry-run YOL` ve
`folder preview AD` dosya sayısını, toplam boyutu, kaç şeyin yok sayıldığını,
yok sayılan en büyük 10 klasörü ve en çok dosya içeren 10 klasörü gösterir.
Yeni eklenen bir klasöre zamanlanmış çalıştırmalar 10 dakika dokunmaz. Bu
sürede yok sayma kurallarını ayarlayabilirsin.

**Yok sayma dosyaları.** Yedeklenen bir klasöre ya da alt klasörüne
`.offsiteignore` dosyası koy. `.gitignore` söz dizimiyle yazılır, `!` ile bir
yolu geri alabilirsin. Önbellek ve derleme çıktısı gibi yeniden üretilebilen
klasörler zaten atlanır: `node_modules/`, `.venv/`, `DerivedData/`, `Pods/`,
`.build/`, bir `Cargo.toml` yanındaki `target/` ve benzerleri. `.git/`
klasörleri **yedeklenir**, çünkü gönderilmemiş geçmiş yeniden üretilemez.

**Kilitli klasörler.** `--lock` ile eklenen bir klasörün dosya içerikleri ve
adları yüklenmeden önce rclone'un `crypt` özelliğiyle şifrelenir. Parola macOS
anahtar zincirinde durur. **Parolayı kaybedersen dosyaları da kaybedersin.**

## Harici diskler

```bash
offsite drive add /Volumes/DiskAdi        # parola sorar, diskte "offsite" klasörünü açar
offsite drive list | check AD | remove AD
offsite snapshots [KLASÖR]                # takılı disklerdeki eski sürümler
offsite restore KLASÖR HEDEF [--from AD] [--at KİMLİK]
offsite discover                          # Drive'daki ve takılı disklerdeki yedekler, bu Mac'te kurulu olmasalar da
```

**Yeni bir Mac'te.** Aynı Google hesabıyla giriş yapıp aynı diskleri
ekledikten sonra `offsite discover`, henüz hiçbir şey kurulmamışken orada ne
olduğunu listeler. Drive'daki bir yedeği `offsite folder restore AD HEDEF`
geri getirir (kilitliyse `--password-stdin` ile). Diskteki bir yedeği
`offsite restore AD HEDEF --from DİSK` geri getirir.

Offsite diskte yalnızca `offsite` klasörüne dokunur. Diski hiçbir zaman
biçimlendirmez, silmez, var olan bir yedeği de değiştirmez. Yedek, diskin
parolasıyla şifrelenir. **Parolayı kaybedersen o diskteki yedekler
açılamaz.** Yedek, Offsite olmadan da okunabilir:
`restic -r /Volumes/DiskAdi/offsite snapshots`.

## iPhone

```bash
offsite init      # telefonu seç, yedek şifrelemesini aç, parolayı anahtar zincirine kaydet
offsite doctor    # her şeyin hazır olduğunu denetle
offsite run       # telefonu yedekle, sonra yedeği hedeflere gönder
```

iPhone'u kabloyla bağla, kilidini aç ve **Güven**'e dokun. Tam yedek, Mac'te
telefonda kullanılan kadar boş yer ister. Bu çoğu zaman 50 ile 250 GB
arasıdır. İlk yükleme bir günden uzun sürebilir, sonraki çalıştırmalar
yalnızca değişen dosyaları gönderir.

| | |
|---|---|
| WhatsApp sohbetleri ve medyası dahil tüm iPhone'u yedekleme | Evet |
| Bu yedekten tüm iPhone'u geri yükleme | Evet, Finder ile |
| Bilgisayar olmadan yalnızca iPhone'la yedekleme | Hayır. iOS yalnızca güvenilen bir bilgisayarın yedek almasına izin verir |
| Telefonu geri yüklemeden yalnızca WhatsApp'ı geri yükleme | Hayır. iOS yalnızca yedeğin tamamını geri yükler |

**Yedek parolasını kaybedersen yedekleri kimse açamaz.**

## Verilerin nasıl korunur

- iPhone yedeği Mac'e ulaşmadan önce telefonda şifrelenir. Şifreleme kapalıyken
  Offsite hiçbir şeyi yedeklemez ve göndermez.
- Değiştirdiğin ya da sildiğin dosyalar hemen yok olmaz. Drive'da geçmiş
  klasörüne gider, disklerde eski sürümlerde kalır.
- Kayıp ya da birden boşalmış bir kaynak klasör "her şeyi sil" diye
  yorumlanmaz.
- Parolalar anahtar zincirinde durur. Hiçbir zaman bir dosyaya ya da komut
  satırına yazılmaz.
- Dosyaların yalnızca senin kurduğun hedeflere gider. Offsite'ın sunucusu ve
  analitiği yok. Ayrıntılar: [PRIVACY.md](PRIVACY.md).

## Daha fazlası

Tüm komutlar, ayarlar tablosu, nasıl çalıştığı ve depo düzeni İngilizce
[README.md](README.md) dosyasında.

## Lisans

Offsite, [GNU Genel Kamu Lisansı v3.0 ya da sonrası](LICENSE) ile
yayımlanır. [rclone](https://rclone.org),
[rustic](https://github.com/rustic-rs/rustic),
[restic](https://restic.net) biçimi ve
[idevice](https://github.com/jkcoxson/idevice) üzerine kuruludur. Apple,
Google ve WhatsApp ile bir bağı yoktur.
