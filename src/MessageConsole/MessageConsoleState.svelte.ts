import { getContext, setContext } from 'svelte'
import type { Message } from './Message'

export class MessageConsoleState {
   messages = $state<Message[]>([])

   add_message(message: Message) {
      this.messages.push(message)
   }
}

const KEY = Symbol('MessageConsoleState')

export function initMessageConsoleState() {
   return setContext(KEY, new MessageConsoleState())
}

export function getMessageConsoleState() {
   return getContext<MessageConsoleState>(KEY)
}
