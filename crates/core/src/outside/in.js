// Gives the pass to the door, which keeps it in a cookie. It can come after the # of a link, which no server sees.
const form = document.querySelector("form"), field = form.querySelector("input"), says = form.querySelector("[role=status]");

async function open(pass, replace) {
  says.textContent = "";
  const answer = await fetch("/.cell/in", { method: "POST", body: pass, headers: replace ? { "cell-replace": "yes" } : {} }).catch(() => null);
  if (answer?.ok) return location.replace(await answer.text());
  if (answer?.status === 409) {
    const other = document.createElement("button"), keep = document.createElement("button");
    other.textContent = "Use the new pass";
    other.onclick = (e) => { e.preventDefault(); open(pass, true); };
    keep.textContent = "Keep the one I have";
    keep.onclick = (e) => { e.preventDefault(); location.replace("/"); };
    return says.replaceChildren("This browser has another pass already. If someone sent you this link, what you do next counts as theirs.", keep, other);
  }
  says.textContent = answer?.status === 401 ? "This pass isn't good, or it has ended." : "It can't be reached now.";
}

form.addEventListener("submit", (e) => { e.preventDefault(); open(field.value.trim()); });
const given = location.hash.slice(1);
if (given) {
  history.replaceState(null, "", location.pathname);
  open(given);
}
