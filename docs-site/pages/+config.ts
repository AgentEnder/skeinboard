import vikeReact from 'vike-react/config';
import type { Config } from 'vike/types';
import { SITE_NAME, SITE_TAGLINE } from '../site';

export default {
  title: SITE_NAME,
  description: SITE_TAGLINE,
  prerender: true,
  passToClient: ['navigation'],
  extends: [vikeReact],
} satisfies Config;
