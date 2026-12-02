# Release and catalog keys

The minisign public keys every Verso build trusts, built into the binary by
`build.rs`:

- `main.pub`: signs every release.
- `backup.pub`: kept offline; signs a release that ships a new main key if the
  main secret key is lost.
- `catalog.pub`: signs the dictionary catalog, and nothing else. Its secret
  key has no password and lives in the `DICTIONARY_CATALOG_KEY` GitHub secret,
  so the monthly dictionaries workflow can sign. The app never trusts it for a
  release, so a leaked catalog key can't ship code. Create it with `minisign -G
  -W -p crates/verso-update/keys/catalog.pub -s ~/.minisign/verso-catalog.key`;
  a new one reaches users with the next release.

Only public keys belong here. The release secret keys stay on the developer's
machine, password-protected and backed up. Create each pair with `minisign -G -p
crates/verso-update/keys/NAME.pub -s ~/.minisign/verso-NAME.key`. The backup
key only signs a release that ships a new main key; if both secret keys are
lost, everyone has to update by hand once.

A build without keys can't verify any release.
