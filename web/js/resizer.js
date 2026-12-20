import { $ } from "./state.js";
import { isMobileViewport } from "./mobile.js";

const DEFAULT_LEFT = 248;
const DEFAULT_RIGHT = 300;
const MIN_LEFT = 180;
const MAX_LEFT = 480;
const MIN_RIGHT = 220;
const MAX_RIGHT = 540;
const MIN_CENTER = 320;

export function syncDesktopPaneWidths() {
  const sidebar = document.querySelector(".sidebar");
  const inspector = $("inspector");
  if (!sidebar || !inspector) return;

  if (isMobileViewport()) {
    sidebar.style.width = "";
    inspector.style.width = "";
    return;
  }

  const clampLeft = (w) => {
    const maxAvail = Math.max(MIN_LEFT, window.innerWidth - inspector.offsetWidth - MIN_CENTER);
    return Math.round(Math.min(Math.max(w, MIN_LEFT), Math.min(MAX_LEFT, maxAvail)));
  };
  const clampRight = (w) => {
    const maxAvail = Math.max(MIN_RIGHT, window.innerWidth - sidebar.offsetWidth - MIN_CENTER);
    return Math.round(Math.min(Math.max(w, MIN_RIGHT), Math.min(MAX_RIGHT, maxAvail)));
  };

  try {
    const savedL = Number(localStorage.getItem("mtag_sidebar_w"));
    if (savedL >= MIN_LEFT && savedL <= MAX_LEFT) {
      sidebar.style.width = `${clampLeft(savedL)}px`;
    }
    const savedR = Number(localStorage.getItem("mtag_inspector_w"));
    if (savedR >= MIN_RIGHT && savedR <= MAX_RIGHT) {
      inspector.style.width = `${clampRight(savedR)}px`;
    }
  } catch {}
}

export function initPaneResizers() {
  const sidebar = document.querySelector(".sidebar");
  const inspector = $("inspector");
  const leftHandle = $("resizer-left");
  const rightHandle = $("resizer-right");
  if (!sidebar || !inspector || !leftHandle || !rightHandle) return;

  const clampLeft = (w) => {
    const maxAvail = Math.max(MIN_LEFT, window.innerWidth - inspector.offsetWidth - MIN_CENTER);
    return Math.round(Math.min(Math.max(w, MIN_LEFT), Math.min(MAX_LEFT, maxAvail)));
  };
  const clampRight = (w) => {
    const maxAvail = Math.max(MIN_RIGHT, window.innerWidth - sidebar.offsetWidth - MIN_CENTER);
    return Math.round(Math.min(Math.max(w, MIN_RIGHT), Math.min(MAX_RIGHT, maxAvail)));
  };

  syncDesktopPaneWidths();

  const bindDrag = (handle, side) => {
    handle.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      const startX = e.clientX;
      const startW = side === "left" ? sidebar.offsetWidth : inspector.offsetWidth;
      handle.classList.add("active");
      document.body.classList.add("resizing");

      const onMove = (ev) => {
        const dx = ev.clientX - startX;
        if (side === "left") {
          sidebar.style.width = `${clampLeft(startW + dx)}px`;
        } else {
          inspector.style.width = `${clampRight(startW - dx)}px`;
        }
      };

      const onUp = () => {
        handle.classList.remove("active");
        document.body.classList.remove("resizing");
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onUp);
        try {
          if (side === "left") {
            localStorage.setItem("mtag_sidebar_w", String(sidebar.offsetWidth));
          } else {
            localStorage.setItem("mtag_inspector_w", String(inspector.offsetWidth));
          }
        } catch {}
      };

      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onUp);
    });

    // Double-click divider to reset default width
    handle.addEventListener("dblclick", () => {
      if (side === "left") {
        sidebar.style.width = `${DEFAULT_LEFT}px`;
        try {
          localStorage.removeItem("mtag_sidebar_w");
        } catch {}
      } else {
        inspector.style.width = `${DEFAULT_RIGHT}px`;
        try {
          localStorage.removeItem("mtag_inspector_w");
        } catch {}
      }
    });
  };

  bindDrag(leftHandle, "left");
  bindDrag(rightHandle, "right");
}
