            let parentElement = this.parentElement;
            let parentReactive = null;
            return this.wrapper((parentElement) => [
            this.html(`e1`, "button", parentElement,
                { events: { click: [{"handler":"pick","params":[(event) => value(event)]}] } },
                (parentElement) => [
                this.text('x')
                ]),
            this.text('\n')
            ]);
