import type { ComponentProps } from 'react'
import { Menu } from '@base-ui/react/menu'
import { Check } from 'lucide-react'
import s from './mail.module.css'

// Base UI is loaded lazily: main.tsx renders an identical plain trigger until this chunk arrives.
export type Items = Record<string, () => void>
export type DropdownProps = {
  trigger: ComponentProps<'button'>
  align?: 'end'
} & ({ items: Items } | { title: string; value: number; options: number[]; choose: (value: number) => void })
export default function Dropdown({ trigger, align, ...menu }: DropdownProps) {
  return (
    <Menu.Root>
      <Menu.Trigger {...trigger} />
      <Menu.Portal>
        <Menu.Positioner sideOffset={5} align={align} className={s.layer}>
          <Menu.Popup className={s.menu}>
            {'items' in menu ? (
              Object.entries(menu.items).map(([key, fn]) => (
                <Menu.Item key={key} onClick={fn}>
                  {key}
                </Menu.Item>
              ))
            ) : (
              <>
                <small className={s.menuTitle}>{menu.title}</small>
                <Menu.RadioGroup value={menu.value} onValueChange={menu.choose}>
                  {menu.options.map((n) => (
                    <Menu.RadioItem closeOnClick key={n} value={n}>
                      {n}
                      <Menu.RadioItemIndicator>
                        <Check />
                      </Menu.RadioItemIndicator>
                    </Menu.RadioItem>
                  ))}
                </Menu.RadioGroup>
              </>
            )}
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  )
}
