import { byId } from "./dom";

const APPEARANCE_KEY = "plungle.appearance";

/** The head script restores appearance before paint; this wires the Settings disclosure. */
export function wireAppearance(): void {
  const root = document.documentElement;
  const menu = byId<HTMLDetailsElement>("settings");
  const summary = menu.querySelector("summary");
  const radios = menu.querySelectorAll<HTMLInputElement>("input[data-appearance]");

  for (const radio of radios) {
    const setting = radio.dataset.appearance;
    radio.checked = radio.value === root.dataset[setting ?? ""];
    radio.addEventListener("change", () => {
      if (!radio.checked || (setting !== "theme" && setting !== "density")) return;
      root.dataset[setting] = radio.value;
      try {
        localStorage.setItem(APPEARANCE_KEY, JSON.stringify({ theme: root.dataset.theme, density: root.dataset.density }));
      } catch {
        // Blocked storage must not prevent changing appearance for this visit.
      }
    });
  }

  menu.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !menu.open) return;
    event.preventDefault();
    event.stopPropagation();
    menu.open = false;
    summary?.focus();
  });
  menu.addEventListener("focusout", (event) => {
    if (event.relatedTarget instanceof Node && !menu.contains(event.relatedTarget)) menu.open = false;
  });
  document.addEventListener("click", (event) => {
    if (event.target instanceof Node && !menu.contains(event.target)) menu.open = false;
  });
}
