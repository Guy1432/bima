/**
 * An HTML presentation on stage. The page runs live (animations, video, interaction) in an
 * iframe laid out at 1920×1080 and scaled to fit, so the projector and the operator's
 * monitor show the same layout. The bridge inside the page (src-tauri/src/web_bridge.js)
 * steps it when Bima says next / back and answers whether anything moved.
 *
 *   master   – the projector: the real show (sound on, clickable; its keys go through Bima)
 *   follower – the operator's monitor: a muted copy that receives the same steps
 *   static   – a thumbnail: muted, no steps
 */
import { useEffect, useRef } from "react";
import { EV, send, useTauriEvent } from "@/lib/events";
import { webUrl } from "@/lib/media";
import { cn } from "@/lib/utils";
import { FitBox } from "./FitBox";
import type { PlayerRole } from "./players";

export interface WebCmd {
  key: string;
  seq: number;
  dir: 1 | -1;
}
export interface WebStatus {
  key: string;
  role: "master" | "follower";
  /** answer to a step; absent for position updates */
  seq?: number;
  moved?: boolean;
  index?: number;
  total?: number;
}

const W = 1920;
const H = 1080;

export function WebSlide({ file, entry, role, mediaKey }: { file: string; entry: string; role: PlayerRole; mediaKey: string }) {
  const frame = useRef<HTMLIFrameElement>(null);
  const live = role === "master" || role === "follower";

  useTauriEvent<WebCmd>(
    EV.webCmd,
    (cmd) => {
      if (cmd.key !== mediaKey) return;
      frame.current?.contentWindow?.postMessage({ bima: 1, type: "step", dir: cmd.dir, seq: cmd.seq }, "*");
    },
    live,
  );

  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      if (!frame.current || e.source !== frame.current.contentWindow) return;
      const m = e.data as { bima?: number; type?: string; [k: string]: unknown };
      if (m?.bima !== 1) return;
      if (m.type === "ready" && role !== "master") {
        frame.current.contentWindow?.postMessage({ bima: 1, type: "quiet" }, "*");
      }
      if (!live) return;
      const r = role as "master" | "follower";
      if (m.type === "result") send<WebStatus>(EV.webStatus, { key: mediaKey, role: r, seq: m.seq as number, moved: !!m.moved });
      else if (m.type === "pos") send<WebStatus>(EV.webStatus, { key: mediaKey, role: r, index: m.index as number, total: m.total as number });
      // the presenter's clicker / keyboard while the projector page has focus → Bima
      else if (m.type === "key" && role === "master") send(EV.remoteKey, { key: m.key, code: m.code, shift: m.shift });
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [role, live, mediaKey]);

  return (
    <FitBox aspect={W / H} className="bg-black">
      {(w) => (
        <div className="absolute top-0 left-0 origin-top-left" style={{ width: W, height: H, transform: `scale(${w / W})` }}>
          <iframe
            ref={frame}
            src={webUrl(file, entry)}
            title="מצגת HTML"
            loading={role === "static" ? "lazy" : undefined}
            // the operator's copy and thumbnails are pictures, not controls
            className={cn("block h-full w-full border-0 bg-white", role !== "master" && "pointer-events-none")}
            allow="autoplay; fullscreen"
            tabIndex={role === "master" ? undefined : -1}
          />
        </div>
      )}
    </FitBox>
  );
}
