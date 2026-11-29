
module.exports = {
  root: true,

  env: {
    browser: true,
    es2021: true,
  },

  extends: ["eslint:recommended"],

  parserOptions: {
    ecmaVersion: 2022,
    sourceType: "script",
  },

  // popup.html loads these classic scripts in sequence.
  // They intentionally share these global declarations.
  globals: {
    chrome: "readonly",
    browser: "readonly",

    popupExt: "readonly",
    tx: "readonly",
    icon: "readonly",
    cutOnResize: "readonly",

    actionsOf: "readonly",
    statusOf: "readonly",
    stateOf: "readonly",
    setName: "readonly",
    showMenu: "readonly",
    copyText: "readonly",
    sayBriefly: "readonly",
    confirmAsk: "readonly",
    actWhyText: "readonly",
    roving: "readonly",

    installNote: "readonly",
    clockText: "readonly",
    sizeText: "readonly",

    Downloads: "readonly",
  },
};
