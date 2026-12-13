# استضافة سيرفر Vice Link يعمل دائماً

هذا الدليل لكل من يريد سيرفر Vice Link يعمل ليلاً ونهاراً، على كمبيوتره أو على سيرفر مستأجر (VPS). [النسخة الإنجليزية](HOSTING.md).

السيرفر برنامج صغير واحد اسمه `vicelink-server`. لا يحتاج اللعبة ولا كرت شاشة.

## 1. ماذا تحتاج

| | |
| --- | --- |
| **جهاز يبقى شغالاً** | كمبيوتر احتياطي أو VPS. نظام Linux (Debian أو Ubuntu) أو Windows. |
| **عنوان IPv4 عام** | اللاعبون يدخلون إلى `IP:port`. الـ VPS عنده عنوان. في البيت يجب أن يعطيك الراوتر عنواناً عاماً حقيقياً (غير مشترك مع بيوت أخرى، ويسمى CGNAT). |
| **منفذ UDP واحد مفتوح** | `27460` افتراضياً، مفتوح في جدار الحماية (وفي الراوتر إذا كنت في البيت). |
| **اختياري: اسم دومين** | اسم مثل `play.example.com` يشير إلى عنوانك، أسهل من الأرقام. |

**الحجم (تقدير، لم يُقَس بعد):**

| | التقدير |
| --- | --- |
| المعالج | نواة واحدة تكفي من 2 إلى 30 لاعباً. |
| الذاكرة | السيرفر يستعمل أقل من 100 MB. لكن بناءه على الـ VPS (وهذا ما يفعله `deploy.sh`) يحتاج حوالي 2 GB، أو أضف swap. |
| القرص | حوالي 10 GB فارغة: النظام وDocker وملفات البناء والسجلات (14 يوماً) والنسخ الاحتياطية. |
| الإنترنت | كل لاعب يرسل حوالي 30 تحديثاً صغيراً في الثانية، والسيرفر يرسلها لمن هو قريب منه. احسب تقريباً 50 إلى 100 kbit/s لكل لاعب مقابل كل لاعب قريب منه: 16 لاعباً معاً قد يصلون إلى بضعة Mbit/s رفع. الاستهلاك الشهري حسب وقت اللعب؛ VPS بـ 1 TB في الشهر أو أكثر يكفي براحة. |

## 2. كيف يدخل اللاعبون

- **Server Browser** (في قائمة Vice Link): إذا كان السيرفر عاماً ومسجلاً في القائمة، يظهر هناك وحده.
- **Join by Link**: يكتب اللاعب `IP:27460` (أو `play.example.com:27460`). أمر `invite` في الـ console يطبع السطر الذي ترسله لصديقك.

## 3. VPS بنظام Linux (الأفضل)

الـ VPS يعطي عنواناً ثابتاً، والاتصال UDP مباشر إلى السيرفر، وهذا أسلس شيء للعب.

### 3.1 أول مرة (حوالي 15 دقيقة)

1. أنشئ الـ VPS بنظام Debian 12 أو Ubuntu 24.04، و**أضف مفتاح SSH العام** عند الإنشاء.
2. ادخل كـ root (أو المستخدم الافتراضي مع `sudo`) وشغّل سكربت التجهيز مرة واحدة:

   ```bash
   apt-get update && apt-get install -y git
   git clone <رابط هذا المستودع> /opt/vicelink/src
   sudo bash /opt/vicelink/src/mp-server/deploy/setup-vps.sh --user deploy
   ```

   السكربت: ينشئ المستخدم `deploy`، ويجعل دخول SSH بالمفتاح فقط ويمنع دخول root (فقط بعد أن يتأكد أن عند `deploy` مفتاحاً صالحاً، حتى لا تُقفل خارج الجهاز)، ويفتح في جدار الحماية SSH وUDP 27460 فقط، ويشغّل التحديثات الأمنية التلقائية، ويثبّت Docker، وينشئ `/opt/vicelink/data`. يمكنك تشغيله مرة أخرى في أي وقت، فهو يتخطى ما تم.
3. **جرّب الدخول الجديد في نافذة ثانية قبل إغلاق الأولى:** `ssh deploy@<عنوان الـ VPS>`.
4. اكتب عنوان السيرفر واسمه:

   ```bash
   sudo nano /opt/vicelink/src/mp-server/deploy/.env
   ```

   ضع `PUBLIC_ADDRESS=<عنوان الـ VPS>:27460` و`SERVER_NAME`. تعرف العنوان بـ `curl -4 https://ifconfig.me`.
5. ابنِ وشغّل نسخة (tag):

   ```bash
   sudo /opt/vicelink/src/mp-server/deploy/deploy.sh <tag>
   ```

   عندما يطبع `Deployed <tag>` يكون السيرفر شغالاً، ويرجع وحده بعد أي انهيار أو إعادة تشغيل للجهاز.

### 3.2 كل يوم

| ماذا | الأمر |
| --- | --- |
| السجل مباشرة | `sudo docker logs -f vicelink-mp` |
| ملفات السجل (ملف لكل يوم، تُحفظ 14 يوماً) | `/opt/vicelink/data/logs/` |
| الـ console | `sudo docker attach vicelink-mp`، والخروج منه بـ **Ctrl+P ثم Ctrl+Q** (Ctrl+C يوقف السيرفر) |
| أمر واحد بدون الـ console | `echo "say Back in 5 minutes" \| sudo tee /opt/vicelink/data/console.cmd` |
| إيقاف / تشغيل | `cd /opt/vicelink/src/mp-server/deploy && sudo docker compose stop` / `sudo docker compose up -d` |

كل ما يحفظه السيرفر في `/opt/vicelink/data`: `server.ini` (الإعدادات)، `bans.txt`، `economy.txt` (مال وأسلحة كل اللاعبين)، `server.id` (هوية السيرفر في القائمة العامة)، `logs/` و`backups/`. إعدادات `.env` (الاسم، عدد اللاعبين، الظهور في القائمة، العنوان) تغلب نفس الإعدادات في `server.ini`.

### 3.3 بدون Docker (systemd)

ابنِ السيرفر (`cargo build --release -p vicelink-mp-server`)، وانسخ `target/release/vicelink-server` إلى `/opt/vicelink/bin/`، واتبع الخطوات في أول ملف [`mp-server/deploy/vicelink-server.service`](../mp-server/deploy/vicelink-server.service). ثبّت `curl` و`ca-certificates`: على Linux يستعمل السيرفر برنامج `curl` للوصول إلى قائمة السيرفرات (https). التحديث هنا: ابنِ، انسخ البرنامج الجديد فوق القديم، اكتب `update-notice 60 <السبب>` في `console.cmd`، وsystemd يشغّل البرنامج الجديد بعد العد التنازلي. لا يوجد رجوع تلقائي في هذه الطريقة.

## 4. Windows (كمبيوتر احتياطي أو VPS بنظام Windows)

1. ضع مجلد `server` من حزمة Vice Link FULL في مكان ثابت، مثلاً `C:\ViceLink\server`.
2. افتح المنفذ (PowerShell كمسؤول):

   ```powershell
   New-NetFirewallRule -DisplayName "Vice Link server" -Direction Inbound -Protocol UDP -LocalPort 27460 -Action Allow
   ```

   في البيت افتح أيضاً UDP 27460 في الراوتر لهذا الكمبيوتر (أو ضع `upnp = true` في `server.ini`).
3. شغّله مرة بيدك ليُنشئ `server.ini`، وعدّل الإعدادات فيه، وأوقفه بـ `stop`:

   ```bat
   C:\ViceLink\server\vicelink-server.exe --config C:\ViceLink\server\server.ini
   ```

   ليظهر في القائمة العامة أضف `--public --master-url https://vicelink.vicelink-mp.workers.dev --public-address <عنوانك العام>:27460`.
4. **التشغيل مع الكمبيوتر حتى بدون تسجيل دخول:** افتح Task Scheduler ثم *Create Task*:
   - General: *Run whether user is logged on or not*.
   - Triggers: *At startup*.
   - Actions: شغّل `C:\ViceLink\server\vicelink-server.exe` بنفس الإعدادات أعلاه.
   - Settings: *If the task fails, restart every 1 minute*، وأطفئ *Stop the task if it runs longer than*.
5. المهمة ليس لها نافذة، فاستعمل `console.cmd` للأوامر: أمر في كل سطر داخل `C:\ViceLink\server\console.cmd` (مثلاً `echo stop> C:\ViceLink\server\console.cmd`). النتائج تُكتب في السجل داخل `logs\`.

## 5. الـ console

كل سطر في الـ console (أو في `console.cmd`) يعمل كأنه صاحب السيرفر، بدون `/login`:

| الأمر | ماذا يفعل |
| --- | --- |
| `status`، `players` | حالة السيرفر، ومن متصل |
| `who` | من يستطيع الدخول الآن، ولماذا |
| `invite` | السطر الذي ترسله لصديق |
| `say <نص>`، `announce <نص>` | رسالة للجميع باسم "Server" |
| `kick <لاعب> [سبب]`، `ban <لاعب أو اسم> [سبب]`، `unban <اسم>`، `bans` | الإشراف (`ban` يعمل أيضاً على لاعب غير متصل) |
| `money <لاعب>`، `inv <لاعب>`، `give`/`take <لاعب> cash\|bank <مبلغ>`، `give`/`take <لاعب> weapon <اسم>` | الاقتصاد |
| `save` | حفظ الحظر والاقتصاد الآن |
| `backup` | نسخ `server.ini` و`bans.txt` و`economy.txt` و`server.id` إلى `backups/<التاريخ>_<الوقت>/` (تبقى آخر 14 نسخة) |
| `update-notice <ثواني> <السبب>` | عد تنازلي يراه كل لاعب ("Server update in 60 s: <السبب>" عند 60 و30 و10 ومن 5 إلى 1)، ثم إيقاف نظيف |
| `update-cancel` | إلغاء العد التنازلي |
| `stop` | إيقاف نظيف |

المشرفون داخل اللعبة يستطيعون أيضاً `/update-notice` و`/update-cancel` بعد `/login`.

الإيقاف النظيف (`stop`، أو نهاية العد التنازلي، أو Ctrl+C، أو `docker stop`، أو `systemctl stop`): يحفظ، ويخبر اللاعبين، ويحذف السيرفر من القائمة العامة، ويخرج برقم 0.

## 6. التحديث

على VPS بنظام Linux أمر واحد يفعل كل شيء، بدون أي شخص أمام الجهاز:

```bash
ssh deploy@<عنوان الـ VPS> sudo /opt/vicelink/src/mp-server/deploy/deploy.sh <النسخة الجديدة> "أسلحة جديدة وإصلاحات"
```

1. تُحمّل النسخة الجديدة وتُبنى **والسيرفر القديم ما زال يعمل**. إذا فشل البناء لا يتغير شيء.
2. كل لاعب يرى **عداً تنازلياً 60 ثانية مع السبب** ("New version <tag>" إذا لم تكتب سبباً).
3. يتوقف السيرفر بشكل نظيف (حفظ، وإخبار اللاعبين، والخروج من القائمة).
4. تُؤخذ نسخة احتياطية من `data/` في `/opt/vicelink/deploy-backups/` (تبقى آخر 14).
5. تبدأ النسخة الجديدة. خلال 30 ثانية يجب أن يظهر في سجلها أنها تستمع، ويجب أن تبقى شغالة.
6. إذا لم يحدث ذلك، ترجع النسخة السابقة تلقائياً، والسكربت يقول ذلك.

كل خطوة تُكتب في `/opt/vicelink/deploy.log`. اللاعبون يحتاجون نفس رقم الإصدار الرئيسي للمود مثل السيرفر، فحدّث المود والسيرفر معاً.

على Windows: اكتب `update-notice 60 <السبب>` في `console.cmd`، وانتظر حتى تنتهي المهمة، وبدّل `vicelink-server.exe`، وشغّل المهمة من جديد (أو أعد تشغيل الكمبيوتر).

## 7. النسخ الاحتياطي

- أمر `backup` في الـ console في أي وقت. وسكربت التحديث يأخذ نسخة قبل كل تحديث.
- انسخ النسخ الاحتياطية خارج الجهاز من وقت لآخر، مثلاً: `scp -r deploy@<عنوان الـ VPS>:/opt/vicelink/deploy-backups ./vicelink-backups` (الملفات ملك root والمستخدم 10001؛ انسخها إلى مجلد `deploy` بـ `sudo cp` أولاً إذا لزم).
- **احتفظ بـ `server.id`**: يبقي سيرفرك نفس الإدخال في القائمة العامة بعد إعادة التشغيل والنقل. إذا ضاع، يظهر السيرفر كإدخال جديد فقط.

## 8. الأمان

- ادخل إلى الـ VPS بمفتاح SSH فقط؛ بدون كلمات سر، وبدون دخول root (`setup-vps.sh` يفعل هذا).
- افتح فقط SSH ومنفذ UDP الخاص باللعبة.
- اترك التحديثات الأمنية التلقائية شغالة.
- ضع `admin_password` قوية في `server.ini`، أو اتركها فارغة واستعمل الـ console فقط.
- لا تشارك أبداً `server.ini` ولا `server.id` ولا `bans.txt` ولا `economy.txt`. ملف `server.id` فيه السر الذي يثبت أن إدخال القائمة لك.
- السيرفر لا يكتب الأسرار أبداً في سطر أوامر ولا في السجل.

## 9. الاستضافة من البيت بدون فتح منافذ (حل احتياطي)

إذا كان الراوتر لا يسمح بفتح منفذ (أو مزود الإنترنت يشارك عنواناً واحداً بين عدة بيوت)، ضع `tunnel = true` في `server.ini`. عندها يشغّل السيرفر Cloudflare Tunnel، ويدخل اللاعبون برابط `https://…trycloudflare.com`. يعمل بدون أي تغيير في الراوتر، لكنه أقل سلاسة من UDP المباشر: الـ tunnel ينقل اللعب عبر TCP، فضياع حزمة واحدة يؤخّر ما بعدها. استعمل VPS أو منفذاً مفتوحاً عندما تستطيع.
