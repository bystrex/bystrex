// Shared module code: lib/ files run first.
const stopWordIn = (name) => {
  const word = COption.GetOptionString("acme.hello", "stop_word", "");
  return word !== "" && String(name ?? "").toLowerCase().includes(word.toLowerCase());
};
