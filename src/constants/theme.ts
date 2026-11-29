/**
 * 主题回退色：封面动态取色关闭、或当前封面取出的主色饱和度过低时使用的六色主题。
 * 键名持久化在 settings.theme_color。
 */
const themeColors = {
  teal: '#009688',
  indigo: '#3F51B5',
  blue: '#2196F3',
  deepPurple: '#673AB7',
  red: '#E53935',
  amber: '#F2A900',
} as const

export type ThemeColor = keyof typeof themeColors
export type ThemeMode = 'light' | 'dark' | 'system'

export const themeMeta: Record<ThemeColor, { label: string; color: string }> = {
  teal: { label: '青色', color: themeColors.teal },
  indigo: { label: '靛蓝', color: themeColors.indigo },
  blue: { label: '蓝色', color: themeColors.blue },
  deepPurple: { label: '深紫', color: themeColors.deepPurple },
  red: { label: '红色', color: themeColors.red },
  amber: { label: '琥珀', color: themeColors.amber },
}
