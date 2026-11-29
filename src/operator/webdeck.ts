/**
 * Next / back on an HTML presentation. The keys, clicker and watch step the page itself;
 * when the page says nothing moved (its last slide, or its first going back), the show
 * moves on to the next / previous slide in the run-of-show as usual.
 *
 * The answer that counts comes from the copy that plays the show ("master"): the projector,
 * or the operator's monitor while the projector is closed. A page that never answers (didn't load) doesn't trap the show: the
 * second unanswered press moves on.
 */
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import type { WebCmd, WebStatus } from "@/components/stage/WebSlide";
import { EV, send } from "@/lib/events";
import { useSession } from "@/store/session";

/** where the live HTML presentation is, when the page makes it clear (0 = unknown) */
export const useWebDeck = create<{ key: string; index: number; total: number }>(() => ({ key: "", index: 0, total: 0 }));

const ANSWER_MS = 1500; // the first press may try a few keys before it learns the page's own
let seq = 0;
const waiting = new Map<number, { key: string; dir: 1 | -1; timer: ReturnType<typeof setTimeout> }>();
let unanswered = "";

function leave(key: string, dir: 1 | -1) {
  const s = useSession.getState();
  if (s.live.key !== key) return;
  if (dir > 0) s.next();
  else s.prev();
}

/** Returns true if the live slide is an HTML presentation (the press is handled here). */
export function webStep(dir: 1 | -1): boolean {
  const s = useSession.getState();
  if (s.live.slide?.content.kind !== "web") return false;
  const key = s.live.key;
  const id = ++seq;
  const timer = setTimeout(() => {
    waiting.delete(id);
    if (unanswered === key) {
      unanswered = "";
      leave(key, dir);
    } else unanswered = key;
  }, ANSWER_MS);
  waiting.set(id, { key, dir, timer });
  send<WebCmd>(EV.webCmd, { key, seq: id, dir });
  return true;
}

let started = false;
export function startWebDeck() {
  if (started) return;
  started = true;
  void listen<WebStatus>(EV.webStatus, (e) => {
    const st = e.payload;
    if (st.role !== "master") return;
    if (st.seq != null) {
      const w = waiting.get(st.seq);
      if (!w) return;
      clearTimeout(w.timer);
      waiting.delete(st.seq);
      unanswered = "";
      if (!st.moved) leave(w.key, w.dir);
      return;
    }
    useWebDeck.setState({ key: st.key, index: st.index ?? 0, total: st.total ?? 0 });
  });
}
