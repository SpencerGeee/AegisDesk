import { memo } from "react";
import ReactMarkdown from "react-markdown";
import { splitBlocks } from "./format";

const Block = memo(function Block({ md }: { md: string }) {
  return <ReactMarkdown>{md}</ReactMarkdown>;
});

/** Markdown for streamed text: unchanged blocks skip re-parse and re-render, so cost per token stays flat. */
export default function StreamMarkdown({ text }: { text: string }) {
  return (
    <>
      {splitBlocks(text).map((b, i) => (
        <Block key={i} md={b} />
      ))}
    </>
  );
}
