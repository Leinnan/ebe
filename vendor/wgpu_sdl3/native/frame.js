// The browser side of wgpu_sdl3: a wait that ends when the browser is about to draw the page
// again. The program is unwound while it waits (-sASYNCIFY, which the wgpu package links
// with), so the page shows the canvas the program just drew to and takes its input.
addToLibrary({
  ebe_wgpu_sdl3_next_frame__async: true,
  ebe_wgpu_sdl3_next_frame: () => Asyncify.handleAsync(() => new Promise((resolve) => requestAnimationFrame(() => resolve()))),
});
