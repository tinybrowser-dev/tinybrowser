export type Token = "--bg-0" | "--bg-1" | "--bg-2" | "--fg-0" | "--fg-1" | "--fg-2"
export type Rgb = readonly [red: number, green: number, blue: number]
export type Palette = Readonly<Record<Token, Rgb>>

function toRgb(hex: string): Rgb {
  const channel = (start: number): number => Number.parseInt(hex.slice(start, start + 2), 16)
  return [channel(1), channel(3), channel(5)]
}

export function parsePalettes(css: string): { light: Palette; dark: Palette } {
  const scope = /:root\s*\{([^}]*)\}/.exec(css)?.[1]
  if (scope === undefined) throw new Error("Could not find the :root palette block")

  const colours = (token: Token): [light: Rgb, dark: Rgb] => {
    const [, light, dark] =
      new RegExp(
        `${token}:\\s*light-dark\\(\\s*(#[0-9a-f]{6})\\s*,\\s*(#[0-9a-f]{6})\\s*\\)`,
        "i",
      ).exec(scope) ?? []
    if (light === undefined || dark === undefined) {
      throw new Error(`${token} is not a light-dark() pair of six digit hex colours`)
    }
    return [toRgb(light), toRgb(dark)]
  }
  const palette = (side: 0 | 1): Palette => ({
    "--bg-0": colours("--bg-0")[side],
    "--bg-1": colours("--bg-1")[side],
    "--bg-2": colours("--bg-2")[side],
    "--fg-0": colours("--fg-0")[side],
    "--fg-1": colours("--fg-1")[side],
    "--fg-2": colours("--fg-2")[side],
  })

  return { light: palette(0), dark: palette(1) }
}
