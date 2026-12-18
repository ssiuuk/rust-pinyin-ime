Rust Pinyin 拼音输入法
======================

A modern Simplified Chinese pinyin input method for Windows 10 and 11, written in
Rust as a replacement for the discontinued Google Pinyin IME.

GETTING STARTED
  After installing, press Win+Space and pick "Rust Pinyin 拼音输入法".
  If it is not listed, open a command prompt and run:
      "C:\Program Files\RustPinyin\pinyinctl.exe" enable
  (Or Settings > Time & language > Language & region > Chinese (Simplified) >
  Language options > Add a keyboard.)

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
  Shift (tap)            switch Chinese / English
  Ctrl+Delete            remove the highlighted learned word (or hide a word)
  Punctuation            Chinese punctuation in Chinese mode: ，。？！“”《》、

LEARNING
  Every word you choose moves up the list. When you build a phrase from several
  choices (张 then 三), the phrase 张三 is remembered and formed automatically
  next time. Add names and terms by hand:
      pinyinctl add 张三丰 zhang san feng

YOUR DICTIONARY: EXPORT, IMPORT, GOOGLE DRIVE
  pinyinctl export mywords.tsv            save your words to a file
  pinyinctl import mywords.tsv            merge a word list back in
      Also reads Google Pinyin, Sogou, QQ and Rime text exports:
      one word per line with its pinyin and an optional count.

  Google Drive sync (one-time setup, about 5 minutes):
   1. Go to https://console.cloud.google.com/ and create a project.
   2. APIs & Services > Library: enable "Google Drive API".
   3. APIs & Services > OAuth consent screen: choose External, fill in the app
      name and your email, and add yourself as a test user.
   4. APIs & Services > Credentials > Create credentials > OAuth client ID >
      Application type "Desktop app". Download the JSON file.
   5. Save it as %APPDATA%\RustPinyin\google_client.json
   6. Run:  pinyinctl drive sign-in
  Then:
      pinyinctl drive sync          two-way sync now (also runs daily)
      pinyinctl drive backup        upload a dated backup
      pinyinctl drive list          list backups
      pinyinctl drive restore       merge the newest backup back in
  Files are kept in a "RustPinyin" folder in your Drive. The app can only see
  files it created there. Your sign-in is stored encrypted for your Windows user.

NEW POPULAR PHRASES FROM THE INTERNET
  A daily task (pinyinctl maintain) downloads new popular words once a week from
  the sources in %APPDATA%\RustPinyin\sources.txt and adds the ones the built-in
  dictionary lacks. Run it now with:  pinyinctl update --force
  You can also drop any word list (.txt/.tsv/.dict.yaml) into
  %APPDATA%\RustPinyin\dicts\ and it is used right away.

SETTINGS
  %APPDATA%\RustPinyin\settings.ini:
      page_size=7
      full_width_punct=true

FILES
  C:\Program Files\RustPinyin\       program, built-in dictionary
  %APPDATA%\RustPinyin\              your words (userdict.tsv), sync and updates
