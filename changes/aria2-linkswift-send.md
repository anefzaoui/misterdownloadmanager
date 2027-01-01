### Fixed

- **aria2 RPC: LinkSwift's downloads are taken** ([#3274](https://github.com/anefzaoui/misterdownloadmanager/issues/3274), [#2730](https://github.com/anefzaoui/misterdownloadmanager/issues/2730)):
  in Chrome, Edge and Brave, MDM refused a userscript's download when the script named its page, as
  LinkSwift does, though its connection test passed. MDM now takes it as a browser add-on's: with
  the secret, and into MDM's download folders only. In Firefox, or at this computer's network
  address, such a script still needs the steps in
  [Use MDM as an aria2 RPC server](docs/aria2-rpc.md#browser-add-ons-made-for-aria2), and web pages
  themselves are refused as before.
