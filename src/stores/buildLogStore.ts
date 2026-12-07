import { useSyncExternalStore } from "react";
import type { BuildLogEntry } from "../types";

const MAX_LOGS_PER_BUILD = 10_000;
const EMPTY_LOGS: BuildLogEntry[] = [];

type Listener = () => void;

const logsByBuild = new Map<string, BuildLogEntry[]>();
const listenersByBuild = new Map<string, Set<Listener>>();
const pendingNotify = new Set<string>();
let rafId: number | null = null;

function flushNotifications() {
  rafId = null;
  const ids = Array.from(pendingNotify);
  pendingNotify.clear();
  for (const id of ids) {
    const subs = listenersByBuild.get(id);
    if (subs) {
      subs.forEach((fn) => fn());
    }
  }
}

function scheduleNotify(buildId: string) {
  pendingNotify.add(buildId);
  if (rafId === null) {
    rafId = requestAnimationFrame(flushNotifications);
  }
}

export function appendBuildLogs(buildId: string, entries: BuildLogEntry[]) {
  if (!buildId || entries.length === 0) return;
  const prev = logsByBuild.get(buildId) || EMPTY_LOGS;
  let next: BuildLogEntry[];
  if (prev.length + entries.length > MAX_LOGS_PER_BUILD) {
    const keepFromPrev = Math.max(0, MAX_LOGS_PER_BUILD - entries.length);
    const slicedPrev = keepFromPrev > 0 ? prev.slice(prev.length - keepFromPrev) : [];
    next = slicedPrev.concat(
      entries.length > MAX_LOGS_PER_BUILD
        ? entries.slice(entries.length - MAX_LOGS_PER_BUILD)
        : entries
    );
  } else {
    next = prev.concat(entries);
  }
  logsByBuild.set(buildId, next);
  scheduleNotify(buildId);
}

export function clearBuildLogs(buildId: string) {
  if (!buildId) return;
  logsByBuild.set(buildId, EMPTY_LOGS);
  scheduleNotify(buildId);
}

export function getBuildLogsSnapshot(buildId?: string | null): BuildLogEntry[] {
  if (!buildId) return EMPTY_LOGS;
  return logsByBuild.get(buildId) || EMPTY_LOGS;
}

export function pruneBuildLogs(keepBuildIds: Set<string>) {
  for (const id of Array.from(logsByBuild.keys())) {
    if (!keepBuildIds.has(id) && !(listenersByBuild.get(id)?.size)) {
      logsByBuild.delete(id);
    }
  }
}

export function useBuildLogs(buildId?: string | null): BuildLogEntry[] {
  return useSyncExternalStore(
    (onStoreChange) => {
      if (!buildId) return () => {};
      let subs = listenersByBuild.get(buildId);
      if (!subs) {
        subs = new Set();
        listenersByBuild.set(buildId, subs);
      }
      subs.add(onStoreChange);
      return () => {
        subs?.delete(onStoreChange);
        if (subs && subs.size === 0) {
          listenersByBuild.delete(buildId);
        }
      };
    },
    () => getBuildLogsSnapshot(buildId),
    () => EMPTY_LOGS
  );
}
