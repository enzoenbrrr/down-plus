import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type DownloadEvent, type Update } from "@tauri-apps/plugin-updater";
import { isTauriRuntime } from "./tauriBridge";

export interface AppUpdateProgress {
  phase: "downloading" | "installing";
  percent: number | null;
  downloadedBytes: number;
  totalBytes: number | null;
}

export interface AvailableAppUpdate {
  version: string;
  currentVersion: string;
  date: string | null;
  notes: string | null;
  install: (onProgress: (progress: AppUpdateProgress) => void) => Promise<void>;
}

export const APP_VERSION = "26.12.25-beta.4";

export async function getCurrentAppVersion(): Promise<string> {
  if (!isTauriRuntime()) return APP_VERSION;
  try {
    return await getVersion();
  } catch {
    return APP_VERSION;
  }
}

export async function checkForAppUpdate(): Promise<AvailableAppUpdate | null> {
  if (!isTauriRuntime()) {
    const params = new URLSearchParams(window.location.search);
    if (params.get("demo") === "update") {
      return {
        version: "26.12.24-beta",
        currentVersion: APP_VERSION,
        date: new Date().toISOString(),
        notes: "Nouvelles optimisations de téléchargement et améliorations d’interface.",
        install: async (onProgress) => {
          for (let pct = 10; pct <= 100; pct += 15) {
            onProgress({
              phase: "downloading",
              percent: Math.min(pct, 100),
              downloadedBytes: pct * 32_000,
              totalBytes: 3_200_000,
            });
            await new Promise((r) => setTimeout(r, 180));
          }
          onProgress({
            phase: "installing",
            percent: 100,
            downloadedBytes: 3_200_000,
            totalBytes: 3_200_000,
          });
        },
      };
    }
    return null;
  }

  const update: Update | null = await check();
  if (!update) return null;

  return {
    version: update.version,
    currentVersion: update.currentVersion,
    date: update.date ?? null,
    notes: update.body ?? null,
    install: async (onProgress) => {
      let totalBytes: number | null = null;
      let downloadedBytes = 0;

      await update.downloadAndInstall((event: DownloadEvent) => {
        if (event.event === "Started") {
          totalBytes = event.data.contentLength ?? null;
          downloadedBytes = 0;
          onProgress({
            phase: "downloading",
            percent: totalBytes ? 0 : null,
            downloadedBytes: 0,
            totalBytes,
          });
        } else if (event.event === "Progress") {
          downloadedBytes += event.data.chunkLength;
          const percent =
            totalBytes && totalBytes > 0
              ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100))
              : null;
          onProgress({
            phase: "downloading",
            percent,
            downloadedBytes,
            totalBytes,
          });
        } else if (event.event === "Finished") {
          onProgress({
            phase: "installing",
            percent: 100,
            downloadedBytes,
            totalBytes,
          });
        }
      });

      await relaunch();
    },
  };
}
