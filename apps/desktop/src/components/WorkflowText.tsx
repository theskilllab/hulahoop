import type { ComponentProps } from "react";
import RichText from "../RichText";
import { MetaLine } from "../metaLine";

const EXTENSIONS = [MetaLine];

/**
 * The workflow's prose editor: `RichText` with the metadata-line node. It exists
 * so screens can use that editor without importing `metaLine.ts`, which would pull
 * TipTap into the first screen's script instead of the lazily loaded one.
 */
export default function WorkflowText(props: Omit<ComponentProps<typeof RichText>, "extensions">) {
  return <RichText {...props} extensions={EXTENSIONS} />;
}
