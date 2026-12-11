// Toolbar icons (original artwork, 32x32).
const TB_ICONS = {
  add_url: `<svg viewBox="0 0 32 32"><circle cx="14" cy="14" r="11" fill="url(#gb)" stroke="#1a5fb4"/><path d="M3.5 14h21M14 3c-4 4-4 18 0 22M14 3c4 4 4 18 0 22M6 8h16M6 20h16" stroke="#e8f2ff" stroke-width="1.1" fill="none"/><circle cx="24" cy="24" r="6.5" fill="#2e9d34" stroke="#fff" stroke-width="1.2"/><path d="M24 20.5v7M20.5 24h7" stroke="#fff" stroke-width="2.2"/></svg>`,
  resume: `<svg viewBox="0 0 32 32"><rect x="4" y="25" width="24" height="4" rx="1" fill="#6a7c92"/><path d="M12 3h8v11h6l-10 11L6 14h6z" fill="url(#gg)" stroke="#1d7a25"/></svg>`,
  stop: `<svg viewBox="0 0 32 32"><path d="M10.5 3h11L29 10.5v11L21.5 29h-11L3 21.5v-11z" fill="url(#gr)" stroke="#9b1c1c"/><rect x="10" y="10" width="12" height="12" fill="#fff"/></svg>`,
  stop_all: `<svg viewBox="0 0 32 32"><path d="M8 1.5h8L21.5 7v8L16 20.5H8L2.5 15V7z" fill="#e57373" stroke="#9b1c1c"/><path d="M16 11.5h8l5.5 5.5v8L24 30.5h-8L10.5 25v-8z" fill="url(#gr)" stroke="#9b1c1c"/><rect x="16" y="17" width="8" height="8" fill="#fff"/></svg>`,
  delete: `<svg viewBox="0 0 32 32"><path d="M7 3h13l6 6v20H7z" fill="#fff" stroke="#7a8794"/><path d="M20 3v6h6" fill="none" stroke="#7a8794"/><path d="M11 13l10 10M21 13L11 23" stroke="#d32f2f" stroke-width="3.2" stroke-linecap="round"/></svg>`,
  delete_completed: `<svg viewBox="0 0 32 32"><path d="M5 3h13l6 6v20H5z" fill="#fff" stroke="#7a8794"/><path d="M8.5 15l3.5 3.5 7-7" stroke="#2e9d34" stroke-width="2.6" fill="none" stroke-linecap="round"/><circle cx="23" cy="23" r="7" fill="#d32f2f" stroke="#fff" stroke-width="1.2"/><path d="M20 20l6 6M26 20l-6 6" stroke="#fff" stroke-width="2"/></svg>`,
  options: `<svg viewBox="0 0 32 32"><path d="M13.6 2h4.8l.8 3.6 2.6 1.1 3.2-2 3.4 3.4-2 3.2 1.1 2.6 3.6.8v4.8l-3.6.8-1.1 2.6 2 3.2-3.4 3.4-3.2-2-2.6 1.1-.8 3.6h-4.8l-.8-3.6-2.6-1.1-3.2 2-3.4-3.4 2-3.2-1.1-2.6L2 18.4v-4.8l3.6-.8 1.1-2.6-2-3.2 3.4-3.4 3.2 2 2.6-1.1z" fill="url(#gs)" stroke="#55606d"/><circle cx="16" cy="16" r="5" fill="#fff" stroke="#55606d"/></svg>`,
  scheduler: `<svg viewBox="0 0 32 32"><circle cx="16" cy="17" r="12.5" fill="#fff" stroke="#1a5fb4" stroke-width="2"/><path d="M16 9v8l6 4" stroke="#1a5fb4" stroke-width="2.4" fill="none" stroke-linecap="round"/><path d="M5 6l4-3M27 6l-4-3" stroke="#d32f2f" stroke-width="2.4" stroke-linecap="round"/></svg>`,
  start_queue: `<svg viewBox="0 0 32 32"><rect x="3" y="5" width="16" height="4" fill="#7a8794"/><rect x="3" y="13" width="16" height="4" fill="#7a8794"/><rect x="3" y="21" width="10" height="4" fill="#7a8794"/><path d="M17 15l12 7.5L17 30z" fill="url(#gg)" stroke="#1d7a25"/></svg>`,
  stop_queue: `<svg viewBox="0 0 32 32"><rect x="3" y="5" width="16" height="4" fill="#7a8794"/><rect x="3" y="13" width="16" height="4" fill="#7a8794"/><rect x="3" y="21" width="10" height="4" fill="#7a8794"/><rect x="17" y="17" width="12" height="12" fill="url(#gr)" stroke="#9b1c1c"/></svg>`,
  grabber: `<svg viewBox="0 0 32 32"><g stroke="#55606d" fill="none" stroke-width="1.3"><circle cx="16" cy="16" r="4"/><circle cx="16" cy="16" r="8.5"/><circle cx="16" cy="16" r="13"/><path d="M16 2v28M2 16h28M6 6l20 20M26 6L6 26"/></g><circle cx="16" cy="16" r="3" fill="#212121"/></svg>`,
};
const TB_DEFS = `<svg width="0" height="0" style="position:absolute"><defs>
<linearGradient id="gb" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#6ab7ff"/><stop offset="1" stop-color="#1c6fd1"/></linearGradient>
<linearGradient id="gg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#7ee07f"/><stop offset="1" stop-color="#2a9d31"/></linearGradient>
<linearGradient id="gr" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ff7b7b"/><stop offset="1" stop-color="#c62828"/></linearGradient>
<linearGradient id="gs" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#e3e8ee"/><stop offset="1" stop-color="#9aa6b3"/></linearGradient>
</defs></svg>`;
