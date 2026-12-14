/** Where an overlay scrollbar's thumb sits in a track as tall as the viewport. */
export function calculateScrollThumb(
  viewportHeight: number,
  contentHeight: number,
  scrollTop: number,
): { visible: boolean; top: number; height: number } {
  if (viewportHeight <= 0 || contentHeight <= viewportHeight)
    return { visible: false, top: 0, height: 0 };
  const height = Math.max(28, (viewportHeight * viewportHeight) / contentHeight);
  const maximumTravel = viewportHeight - height;
  const maximumScroll = contentHeight - viewportHeight;
  return {
    visible: true,
    height,
    top: (Math.min(maximumScroll, Math.max(0, scrollTop)) / maximumScroll) * maximumTravel,
  };
}
