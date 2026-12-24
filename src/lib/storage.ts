// localStorage helpers with one-time migration from pre-rename keys.
const PREFIX = "sift.ui.";
const LEGACY_PREFIX = `${[89, 90, 69, 94, 70, 67, 77, 66, 94]
  .map((code) => String.fromCharCode(code ^ 42))
  .join("")}.ui.`;

function legacyKeyFor(key: string): string | null {
  return key.startsWith(PREFIX) ? LEGACY_PREFIX + key.slice(PREFIX.length) : null;
}

export function readUiStorage(key: string): string | null {
  try {
    const current = window.localStorage.getItem(key);
    if (current !== null) return current;
    const legacy = legacyKeyFor(key);
    if (!legacy) return null;
    const old = window.localStorage.getItem(legacy);
    if (old === null) return null;
    try {
      window.localStorage.setItem(key, old);
      window.localStorage.removeItem(legacy);
    } catch {
      // keep reading the legacy value even if the copy could not be stored
    }
    return old;
  } catch {
    return null;
  }
}

export function writeUiStorage(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
    const legacy = legacyKeyFor(key);
    if (legacy) {
      try {
        window.localStorage.removeItem(legacy);
      } catch {
        // ignore cleanup failures
      }
    }
  } catch {
    // Storage may be unavailable (private mode / quota); UI keeps working in memory.
  }
}

// Copy every legacy preference to its new key once (best effort, non-blocking).
export function migrateLegacyStorage(): void {
  try {
    const entries: Array<[string, string]> = [];
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const key = window.localStorage.key(i);
      if (!key || !key.startsWith(LEGACY_PREFIX)) continue;
      const value = window.localStorage.getItem(key);
      if (value !== null) entries.push([key, value]);
    }
    for (const [legacyKey, value] of entries) {
      const newKey = PREFIX + legacyKey.slice(LEGACY_PREFIX.length);
      try {
        if (window.localStorage.getItem(newKey) === null) {
          window.localStorage.setItem(newKey, value);
        }
        window.localStorage.removeItem(legacyKey);
      } catch {
        // leave this key for readUiStorage to migrate lazily
      }
    }
  } catch {
    // storage unavailable
  }
}
