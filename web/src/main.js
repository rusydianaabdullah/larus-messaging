import { mount } from 'svelte'
import './app.css'
import { applyTheme } from './lib/ui.js'

applyTheme()
import App from './App.svelte'

export default mount(App, { target: document.getElementById('app') })
