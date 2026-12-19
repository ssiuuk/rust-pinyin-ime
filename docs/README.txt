Rust Pinyin 拼音輸入法
======================

A modern pinyin input method for Windows 10 and 11, written in Rust as a
replacement for the discontinued Google Pinyin IME. It types Traditional Chinese
by default (standard, Taiwan or Hong Kong forms) and Simplified Chinese on request.

GETTING STARTED
  After installing, press Win+Space and pick "Rust Pinyin 拼音輸入法".
  It is added under Chinese (Traditional, Taiwan). If it is not listed, run:
      "C:\Program Files\RustPinyin\pinyinctl.exe" enable
  To also list it under Chinese (Simplified, PRC):
      "C:\Program Files\RustPinyin\pinyinctl.exe" enable simplified
  (The output script is a setting, so either entry types Traditional or Simplified.)

UPGRADING
  Run the new installer over the old one; no restart is needed and your words
  are kept. Apps that were open keep using the previous version until you
  close and reopen them (the taskbar and Start menu: sign out and in, or
  restart Explorer). Leftover old files are removed by the next upgrade.

MENU AND SETTINGS
  The taskbar shows 繁 (Traditional), 简 (Simplified) or 英 (English) next to the
  language indicator. Click it to switch Chinese/English; right-click it for the
  menu: Traditional/Simplified, Chinese punctuation, import/export, Google Drive
  sync, popular phrase update, user folder and Settings.
  Start menu > Rust Pinyin > Rust Pinyin Settings opens the settings window.

SWITCHING
  Shift (tap alone)      Chinese / English, as in Google Pinyin. In Settings you
                         can use Left Shift only, Right Shift only, Ctrl, Caps Lock
                         or nothing instead.
  Ctrl+Shift+F           Traditional / Simplified
  Ctrl+.                 Chinese / English punctuation
  Ctrl+Shift+K           punctuation keyboard: click a symbol, or press the key
                         shown on it (1 = ，  Q = 「  A = “ ...). Esc closes it.
                         Also in the taskbar menu.

  If tapping Shift doesn't switch in some app, create an empty file named
  keylog.txt in %APPDATA%\RustPinyin, reopen the app, tap Shift a few times and
  send that file: it records which keys the app passes to the input method.

TYPING
  Type pinyin            nihaoshijie  -> 你好世界   (whole sentences are formed)
  Abbreviations          bj -> 北京, zhg -> 中国, wsz -> 我是中...
  Space / 1-9            choose a candidate (Space = highlighted one)
  - / =  or PgUp/PgDn    previous / next page
  Arrow keys             move the highlight
  '                      separate syllables: xi'an -> 西安
  Enter                  type the letters as they are
  Esc                    cancel
  Backspace              delete a letter; after a partial choice, undo it
  Ctrl+Delete            remove the highlighted learned word (or hide a word)
  Punctuation            Chinese punctuation in Chinese mode: ，。？！“”《》、

FUZZY PINYIN
  If you don't distinguish some sounds, tick them in Settings > Fuzzy pinyin:
  z=zh, c=ch, s=sh, n=l, an=ang, en=eng, in=ing. Then zongguo also gives 中國.
  Or:  pinyinctl set fuzzy z-zh,s-sh,in-ing      (pinyinctl set fuzzy none to clear)

LEARNING
  Every word you choose moves up the list. When you build a phrase from several
  choices (张 then 三), the phrase 张三 is remembered and formed automatically
  next time. Add names and terms by hand:
      pinyinctl add 張三豐 zhang san feng      (or just: pinyinctl add 張三豐)
  The pinyin is optional: pinyinctl add 周杰倫 works it out (for characters
  with several readings, like 長 or 行, from the words around them), and word
  lists with just one word per line can be imported.
  Words can be added or imported in Traditional or Simplified; they are offered
  in both scripts, and your own Traditional spelling is kept.

YOUR DICTIONARY: EXPORT, IMPORT, GOOGLE DRIVE
  Use Settings (or the taskbar menu) > Import / Export, or from a command prompt:
  pinyinctl export mywords.tsv            save your words to a file
  pinyinctl import mywords.tsv            merge a word list back in
      Also reads Google Pinyin, Sogou, QQ and Rime text exports:
      one word per line with its pinyin and an optional count.

  Google Drive sync, the easy way (Google Drive for desktop):
   1. Install Google Drive for desktop (https://www.google.com/drive/download/)
      and sign in. Your Drive appears as a drive, usually G:\My Drive.
   2. In Settings, click Google Drive > Set up… and choose your Google Drive
      folder (e.g. G:\My Drive). (Or: pinyinctl drive folder auto)
  Your words are kept in My Drive\RustPinyin\userdict.tsv and merged with every
  PC that uses the same folder: at sign-in, every 2 hours, or with Sync now. Any folder works:
      pinyinctl drive folder "D:\Dropbox\RustPinyin"      pinyinctl drive folder off

  Google Drive sync without Drive for desktop (one-time setup, about 5 minutes):
   1. Go to https://console.cloud.google.com/ and create a project.
   2. APIs & Services > Library: enable "Google Drive API".
   3. APIs & Services > OAuth consent screen: choose External, fill in the app
      name and your email, and add yourself as a test user.
   4. APIs & Services > Credentials > Create credentials > OAuth client ID >
      Application type "Desktop app". Download the JSON file.
   5. Save it as %APPDATA%\RustPinyin\google_client.json
   6. In Settings, click Google Drive > Set up… and choose that file
      (or save it as %APPDATA%\RustPinyin\google_client.json and run
      pinyinctl drive sign-in).
  Then:
      pinyinctl drive sync          two-way sync now (also runs every 2 hours)
      pinyinctl drive backup        save a dated backup
      pinyinctl drive list          list backups
      pinyinctl drive restore       merge the newest backup back in
  Files are kept in a "RustPinyin" folder in your Drive. The app can only see
  files it created there. Your sign-in is stored encrypted for your Windows user.

NEW POPULAR PHRASES FROM THE INTERNET
  A scheduled task (pinyinctl maintain, at sign-in and every 2 hours) downloads new popular words once a week from
  the sources in %APPDATA%\RustPinyin\sources.txt and adds the ones the built-in
  dictionary lacks. Run it now with:  pinyinctl update --force
  You can also drop any word list (.txt/.tsv/.dict.yaml) into
  %APPDATA%\RustPinyin\dicts\ and it is used right away.

SETTINGS FILE
  The settings window writes %APPDATA%\RustPinyin\settings.ini:
      script=traditional        (traditional, traditional-tw, traditional-hk, simplified)
      switch_key=shift          (shift, lshift, rshift, ctrl, capslock, none)
      start_in_english=false
      page_size=7
      full_width_punct=true
  Or from a command prompt:  pinyinctl set script simplified

FILES
  C:\Program Files\RustPinyin\       program, built-in dictionary
  %APPDATA%\RustPinyin\              your words (userdict.tsv), sync and updates
