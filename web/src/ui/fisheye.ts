/**
 * Fish-eye focus for long text (after Amelia Wattenberger's "Fish eye for
 * text"): the passage under the cursor at full size, its neighbours smaller,
 * and everything further away compressed to a texture that still shows the
 * shape of the document.
 */

/** Smallest scale: about 5 px at a 15 px body size, a texture rather than text. */
export const textureScale = 0.35;

/** Scale of a passage `distance` passages away from the focus; 1 at the focus. */
export const fisheyeScale = (distance: number): number => {
  const d = Math.abs(distance);
  // Halve the excess over the texture scale with each step: 1, 0.68, 0.51, 0.43 ...
  return textureScale + (1 - textureScale) * 0.5 ** d;
};

/**
 * Split text into passages at sentence ends. Joining the passages gives the
 * text back exactly, so nothing is lost or reordered by the fish-eye view.
 */
export const splitPassages = (text: string): ReadonlyArray<string> =>
  text.match(/[^.!?\n]*(?:[.!?]+|\n+|$)\s*/g)?.filter((passage) => passage.length > 0) ?? [];
