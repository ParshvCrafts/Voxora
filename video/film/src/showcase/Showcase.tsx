// Launch film v3, "Your voice is the light". Script and claims: video/video-v3.md.
import React from "react";
import { AbsoluteFill, Audio, staticFile } from "remotion";
import { C, FrameCtx, hit, rand, useFonts, useFrameCtx } from "./kit";
import { VoiceLine, Dots } from "./VoiceLine";
import { Apps, Code, Email, End, Fast, Key, Maths, Prompt, Slow, Stats, Talk, Where, levelAt } from "./scenes";

// Camera shake on the big hits only.
const HITS: [number, number][] = [[10, 26], [27.6, 5], [49.2, 7], [62, 16], [68, 8], [71, 8], [74, 8]];

export const Showcase: React.FC<{ audio?: boolean }> = ({ audio = true }) => {
  const ctx = useFrameCtx(), ready = useFonts(), { b, t } = ctx;
  if (!ready) return null;
  const shake = HITS.reduce((a, [at, amp]) => a + hit(b, at, 0.35) * amp, 0), f = Math.floor(t * 14);
  const level = b < 14 ? 0.75 + 0.5 * hit(t % 1, 0, 0.35) : b < 24 ? levelAt("p1", b, 14.9, 20.9) : b < 46 ? levelAt("m1", b, 37.8, 40.8) : 0.55;
  return (
    <FrameCtx.Provider value={ctx}>
      <AbsoluteFill style={{ background: C.ink, overflow: "hidden" }}>
        <AbsoluteFill style={{ transform: shake > 0.3 ? `translate(${(rand(f) - 0.5) * shake * 2}px, ${(rand(f + 77) - 0.5) * shake * 2}px) scale(${1 + shake / 900})` : undefined }}>
          <Dots strength={0.75} />
          <VoiceLine level={level} />
          <Talk /><Prompt /><Maths /><Where />
          <Fast /><Slow /><Key /><Email /><Code /><Apps /><Stats /><End />
        </AbsoluteFill>
      </AbsoluteFill>
      {audio && <Audio src={staticFile("audio/showcase.wav")} />}
    </FrameCtx.Provider>
  );
};
