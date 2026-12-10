# Translating Verso

Verso's interface text lives in this folder, one file per language, in the
[Fluent](https://projectfluent.org/) format: `en.ftl` is English, `ru.ftl`
Russian. Messages whose ID starts with `web-` are the Wi-Fi transfer web page.

## Adding a language

1. Copy `en.ftl` to `<code>.ftl`, where `<code>` is the language's code,
   such as `de.ftl` or `pt-BR.ftl`. Verso finds the file by itself.
2. Set `locale-name` to the language's name in that language (`Deutsch`),
   and `decimal-separator` to the character between the whole and the
   fractional part of a number (`,` in German).
3. Translate the text after each `=`. Keep the message IDs on the left and
   every `{ $variable }` as they are; you can move a variable within the text.
4. For numbers, use Fluent's plural selectors with your language's categories
   (`one`, `few`, `many`, `other`, …), keeping the `*` on the default:

   ```
   browse-count-books =
       { $count ->
           [one] { $count } Buch
          *[other] { $count } Bücher
       }
   ```

   The [Fluent syntax guide](https://projectfluent.org/fluent/guide/) explains
   selectors and the rest of the format.

A partial translation is fine: any message missing from your file shows in
English. To list what your file still lacks:

```
cargo test -p verso missing_translations -- --ignored --nocapture
```

## Checking your file

```
cargo test -p verso i18n
```

checks that the file parses, names itself, uses only IDs and variables that
English has, and so on. Long translations must still fit: `cargo test` also
runs every screen's fit checks (the Welcome screen, settings rows, buttons,
prompts) in every language, on every supported screen size, and names the text
that overflows. Shorten that text rather than abbreviating it past
recognition.

## Sending it

Open a pull request on [GitHub](https://github.com/ShaderCompilation/Verso)
with your `.ftl` file. You don't need to change any code.
